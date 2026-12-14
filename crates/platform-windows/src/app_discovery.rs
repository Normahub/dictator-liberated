//! Contract 2.10b: Windows Registry / Program Files application discovery across the 9 curated capability profiles.

use dictator_liberated_platform_common::AppCapabilityProfile;

/// Classifies a Windows application display name/executable against the 9 curated capability profiles.
#[must_use]
pub fn classify_windows_app_entry(name: &str, exe_or_publisher: &str) -> Vec<AppCapabilityProfile> {
    let hay = format!("{name} {exe_or_publisher}").to_ascii_lowercase();
    let mut profiles = Vec::new();
    if [
        "code",
        "visual studio",
        "jetbrains",
        "intellij",
        "cursor",
        "zed",
        "notepad++",
        "sublime",
    ]
    .iter()
    .any(|k| hay.contains(k))
    {
        profiles.push(AppCapabilityProfile::CodeEditorIde);
    }
    if [
        "windows terminal",
        "powershell",
        "wezterm",
        "alacritty",
        "git bash",
    ]
    .iter()
    .any(|k| hay.contains(k))
    {
        profiles.push(AppCapabilityProfile::TerminalShell);
    }
    if ["chrome", "firefox", "edge", "brave", "vivaldi", "arc"]
        .iter()
        .any(|k| hay.contains(k))
    {
        profiles.push(AppCapabilityProfile::Browser);
    }
    if [
        "figma",
        "blender",
        "photoshop",
        "illustrator",
        "gimp",
        "inkscape",
    ]
    .iter()
    .any(|k| hay.contains(k))
    {
        profiles.push(AppCapabilityProfile::DesignCreative);
    }
    if [
        "microsoft 365",
        "excel",
        "word",
        "powerpoint",
        "libreoffice",
    ]
    .iter()
    .any(|k| hay.contains(k))
    {
        profiles.push(AppCapabilityProfile::OfficeProductivity);
    }
    if ["obsidian", "notion", "onenote", "logseq", "anki"]
        .iter()
        .any(|k| hay.contains(k))
    {
        profiles.push(AppCapabilityProfile::NotesKnowledge);
    }
    if ["telegram", "slack", "discord", "teams", "zoom", "outlook"]
        .iter()
        .any(|k| hay.contains(k))
    {
        profiles.push(AppCapabilityProfile::Communication);
    }
    if ["vlc", "obs", "audacity", "spotify", "ffmpeg", "davinci"]
        .iter()
        .any(|k| hay.contains(k))
    {
        profiles.push(AppCapabilityProfile::MediaAudioVideo);
    }
    if [
        "dbeaver", "pgadmin", "postman", "insomnia", "docker", "ssms",
    ]
    .iter()
    .any(|k| hay.contains(k))
    {
        profiles.push(AppCapabilityProfile::DatabaseDevTools);
    }
    profiles
}

#[cfg(target_os = "windows")]
mod win {
    use std::path::{Path, PathBuf};

    use async_trait::async_trait;
    use dictator_liberated_platform_common::{
        AppDiscovery, CompanionClientInfo, DiscoveredApp, PlatformResult, StagedAssetStatus,
    };

    use super::classify_windows_app_entry;

    #[derive(Debug, Default, Clone)]
    pub struct WindowsAppDiscovery;

    #[async_trait]
    impl AppDiscovery for WindowsAppDiscovery {
        async fn scan_installed_apps(&self) -> PlatformResult<Vec<DiscoveredApp>> {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let mut apps = Vec::new();
            let out = tokio::process::Command::new("powershell.exe")
                .args([
                    "-NoProfile",
                    "-Command",
                    "Get-ItemProperty HKLM:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*,HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\* -ErrorAction SilentlyContinue | Where-Object {$_.DisplayName} | ForEach-Object {\"$($_.DisplayName)|$($_.InstallLocation)|$($_.DisplayVersion)\"}",
                ])
                .creation_flags(CREATE_NO_WINDOW)
                .output()
                .await;
            if let Ok(o) = out {
                for line in String::from_utf8_lossy(&o.stdout).lines() {
                    let mut parts = line.splitn(3, '|');
                    let name = parts.next().unwrap_or("").trim();
                    let loc = parts.next().unwrap_or("").trim();
                    let ver = parts.next().unwrap_or("").trim();
                    if name.is_empty() {
                        continue;
                    }
                    let matches = classify_windows_app_entry(name, loc);
                    if !matches.is_empty() {
                        apps.push(DiscoveredApp {
                            id: name.to_ascii_lowercase().replace(' ', "-"),
                            name: name.to_string(),
                            path: PathBuf::from(loc),
                            version: (!ver.is_empty()).then(|| ver.to_string()),
                            profile_matches: matches,
                        });
                    }
                }
            }
            Ok(apps)
        }

        async fn discover_companion_client(&self) -> PlatformResult<Option<CompanionClientInfo>> {
            Ok(None)
        }

        async fn inspect_staged_asset(&self, path: &Path) -> PlatformResult<StagedAssetStatus> {
            let byte_size = tokio::fs::metadata(path)
                .await
                .map(|m| m.len())
                .unwrap_or(0);
            Ok(StagedAssetStatus {
                path: path.to_path_buf(),
                byte_size,
                growing: false,
                stalled: false,
            })
        }
    }
}

#[cfg(target_os = "windows")]
pub use win::WindowsAppDiscovery;
