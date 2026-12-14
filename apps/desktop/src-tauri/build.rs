use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn main() {
    println!("cargo:rerun-if-changed=capabilities/default.json");

    if let Ok(output) = Command::new("git")
        .args(["rev-parse", "--git-path", "HEAD"])
        .output()
    {
        if output.status.success() {
            let head_path = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !head_path.is_empty() {
                println!("cargo:rerun-if-changed={head_path}");
            }
        }
    }

    let git_commit = Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_string());

    let build_date = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| format_utc_date_from_unix_secs(d.as_secs()))
        .unwrap_or_else(|_| "unknown".to_string());

    println!("cargo:rustc-env=DICTATOR_GIT_COMMIT={git_commit}");
    println!("cargo:rustc-env=DICTATOR_BUILD_DATE={build_date}");

    tauri_build::build();
}

fn format_utc_date_from_unix_secs(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}
