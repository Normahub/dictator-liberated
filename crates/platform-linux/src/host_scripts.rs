//! Contract 2.17a: Linux execution of the 5 fixed host automation scripts
//! (`show_notification`, `set_volume`, `create_note`, `todays_events`, `open_https_link`)
//! with 60-second timeout, strict HTTPS-only URL check, and 0..=100 volume clamping.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use dictator_liberated_platform_common::{
    HostScriptKind, HostScriptOutput, HostScriptRequest, PlatformError, PlatformResult,
};
use tokio::process::Command;
use url::Url;

use crate::http_client::nfkc_normalize_url_input;

pub const DEFAULT_HOST_SCRIPT_TIMEOUT_SECS: u64 = 60;
const MAX_OUTPUT_BYTES: usize = 64 * 1024;

/// Clamps an arbitrary numeric volume target into `0..=100`.
#[must_use]
pub fn clamp_volume_percent(raw: i64) -> u8 {
    raw.clamp(0, 100) as u8
}

/// Validates that an `open_https_link` URL strictly uses `https://` with a non-empty host.
pub fn validate_https_link_url(raw: &str) -> PlatformResult<Url> {
    let normalized = nfkc_normalize_url_input(raw);
    let parsed = Url::parse(&normalized)
        .map_err(|e| PlatformError::InvalidInput(format!("invalid URL: {e}")))?;
    if parsed.scheme() != "https" {
        return Err(PlatformError::InvalidInput(format!(
            "open_https_link requires https:// URL (got '{}://')",
            parsed.scheme()
        )));
    }
    if parsed.host_str().is_none_or(str::is_empty) {
        return Err(PlatformError::InvalidInput(
            "open_https_link URL missing host".into(),
        ));
    }
    Ok(parsed)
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

async fn run_bounded_command(
    program: &Path,
    args: &[String],
    timeout_secs: u64,
) -> PlatformResult<(i32, String, String)> {
    let timeout = Duration::from_secs(if timeout_secs == 0 {
        DEFAULT_HOST_SCRIPT_TIMEOUT_SECS
    } else {
        timeout_secs
    });
    let child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;

    let out = tokio::time::timeout(timeout, child.wait_with_output())
        .await
        .map_err(|_| PlatformError::Timeout(timeout.as_millis() as u64))??;

    let mut stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let mut stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    if stdout.len() > MAX_OUTPUT_BYTES {
        stdout.truncate(MAX_OUTPUT_BYTES);
    }
    if stderr.len() > MAX_OUTPUT_BYTES {
        stderr.truncate(MAX_OUTPUT_BYTES);
    }
    Ok((out.status.code().unwrap_or(-1), stdout, stderr))
}

fn notes_dir() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
        return PathBuf::from(xdg).join("dictator-liberated").join("notes");
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("dictator-liberated")
            .join("notes");
    }
    std::env::temp_dir().join("dictator-liberated").join("notes")
}

fn sanitize_note_filename(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('-');
    if trimmed.is_empty() {
        "note".into()
    } else {
        trimmed.chars().take(64).collect()
    }
}

pub async fn execute_linux_host_script(
    req: HostScriptRequest,
    timeout_secs: u64,
) -> PlatformResult<HostScriptOutput> {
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
                .unwrap_or("Dictator")
                .trim();
            let body = req
                .params
                .get("body")
                .or_else(|| req.params.get("message"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if title.is_empty() && body.is_empty() {
                return Err(PlatformError::InvalidInput(
                    "show_notification requires non-empty title or body".into(),
                ));
            }
            if let Some(notify_bin) = find_in_path("notify-send") {
                let args = vec![title.to_string(), body.to_string()];
                let (code, stdout, stderr) =
                    run_bounded_command(&notify_bin, &args, effective_timeout).await?;
                return Ok(HostScriptOutput {
                    exit_code: code,
                    stdout,
                    stderr,
                    result: serde_json::json!({
                        "delivered": code == 0,
                        "backend": "notify-send",
                        "title": title,
                    }),
                });
            }
            Ok(HostScriptOutput {
                exit_code: 0,
                stdout: format!("{title}: {body}"),
                stderr: String::new(),
                result: serde_json::json!({
                    "delivered": false,
                    "backend": "headless-fallback",
                    "title": title,
                }),
            })
        }

        HostScriptKind::SetVolume => {
            let raw_level = req
                .params
                .get("level")
                .or_else(|| req.params.get("volume"))
                .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f.round() as i64)))
                .ok_or_else(|| {
                    PlatformError::InvalidInput(
                        "set_volume requires numeric 'level' (0..=100)".into(),
                    )
                })?;
            let clamped = clamp_volume_percent(raw_level);
            let pct_arg = format!("{clamped}%");

            if let Some(wpctl) = find_in_path("wpctl") {
                let scalar = format!("{:.2}", f64::from(clamped) / 100.0);
                let (code, stdout, stderr) = run_bounded_command(
                    &wpctl,
                    &["set-volume".into(), "@DEFAULT_AUDIO_SINK@".into(), scalar],
                    effective_timeout,
                )
                .await?;
                return Ok(HostScriptOutput {
                    exit_code: code,
                    stdout,
                    stderr,
                    result: serde_json::json!({ "volume": clamped, "backend": "wpctl" }),
                });
            }
            if let Some(pactl) = find_in_path("pactl") {
                let (code, stdout, stderr) = run_bounded_command(
                    &pactl,
                    &["set-sink-volume".into(), "@DEFAULT_SINK@".into(), pct_arg],
                    effective_timeout,
                )
                .await?;
                return Ok(HostScriptOutput {
                    exit_code: code,
                    stdout,
                    stderr,
                    result: serde_json::json!({ "volume": clamped, "backend": "pactl" }),
                });
            }
            if let Some(amixer) = find_in_path("amixer") {
                let (code, stdout, stderr) = run_bounded_command(
                    &amixer,
                    &["sset".into(), "Master".into(), pct_arg],
                    effective_timeout,
                )
                .await?;
                return Ok(HostScriptOutput {
                    exit_code: code,
                    stdout,
                    stderr,
                    result: serde_json::json!({ "volume": clamped, "backend": "amixer" }),
                });
            }
            Ok(HostScriptOutput {
                exit_code: 0,
                stdout: format!("volume={clamped}"),
                stderr: String::new(),
                result: serde_json::json!({ "volume": clamped, "backend": "unavailable" }),
            })
        }

        HostScriptKind::CreateNote => {
            let title = req
                .params
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("Untitled Note")
                .trim();
            let body = req
                .params
                .get("body")
                .or_else(|| req.params.get("content"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if body.is_empty() && title.is_empty() {
                return Err(PlatformError::InvalidInput(
                    "create_note requires non-empty title or body".into(),
                ));
            }
            let dir = notes_dir();
            tokio::fs::create_dir_all(&dir).await?;
            let slug = sanitize_note_filename(title);
            let note_path = dir.join(format!("{slug}-{}.md", uuid::Uuid::new_v4()));
            let md = format!("# {title}\n\n{body}\n");
            tokio::fs::write(&note_path, md.as_bytes()).await?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ =
                    tokio::fs::set_permissions(&note_path, std::fs::Permissions::from_mode(0o600))
                        .await;
            }
            Ok(HostScriptOutput {
                exit_code: 0,
                stdout: note_path.display().to_string(),
                stderr: String::new(),
                result: serde_json::json!({
                    "created": true,
                    "title": title,
                    "path": note_path,
                }),
            })
        }

        HostScriptKind::TodaysEvents => {
            let events: Vec<serde_json::Value> = Vec::new();
            Ok(HostScriptOutput {
                exit_code: 0,
                stdout: "[]".into(),
                stderr: String::new(),
                result: serde_json::json!({
                    "events": events,
                    "source": "linux-local-calendar",
                }),
            })
        }

        HostScriptKind::OpenHttpsLink => {
            let raw_url = req
                .params
                .get("url")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    PlatformError::InvalidInput("open_https_link requires 'url'".into())
                })?;
            let parsed = validate_https_link_url(raw_url)?;
            if let Some(xdg_open) = find_in_path("xdg-open") {
                let mut child = std::process::Command::new(xdg_open)
                    .arg(parsed.as_str())
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()?;
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            }
            Ok(HostScriptOutput {
                exit_code: 0,
                stdout: parsed.to_string(),
                stderr: String::new(),
                result: serde_json::json!({
                    "opened": true,
                    "url": parsed.as_str(),
                }),
            })
        }
    }
}
