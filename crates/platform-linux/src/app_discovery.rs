//! Contract 2.10b: Linux desktop application discovery across the 9 curated capability profiles.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use dictator_liberated_platform_common::{
    AppCapabilityProfile, AppDiscovery, CompanionClientInfo, DiscoveredApp, PlatformResult,
    StagedAssetStatus,
};

#[derive(Default)]
pub struct LinuxAppDiscovery {
    staged_observations: Mutex<HashMap<PathBuf, (u64, Instant)>>,
}

impl LinuxAppDiscovery {
    #[must_use]
    pub fn classify_desktop_entry(
        id: &str,
        name: &str,
        exec: &str,
        categories: &str,
    ) -> Vec<AppCapabilityProfile> {
        let hay = format!("{id} {name} {exec} {categories}").to_ascii_lowercase();
        let mut profiles = Vec::new();

        if [
            "code",
            "vscode",
            "codium",
            "zed",
            "jetbrains",
            "intellij",
            "clion",
            "rustrover",
            "pycharm",
            "neovim",
            "nvim",
            "emacs",
            "sublime",
            "ide",
            "development",
        ]
        .iter()
        .any(|k| hay.contains(k))
        {
            profiles.push(AppCapabilityProfile::CodeEditorIde);
        }
        if [
            "terminal",
            "alacritty",
            "kitty",
            "ghostty",
            "foot",
            "wezterm",
            "konsole",
            "gnome-terminal",
            "tmux",
            "terminalemulator",
        ]
        .iter()
        .any(|k| hay.contains(k))
        {
            profiles.push(AppCapabilityProfile::TerminalShell);
        }
        if [
            "firefox",
            "chromium",
            "chrome",
            "brave",
            "vivaldi",
            "edge",
            "zen",
            "webbrowser",
            "epiphany",
        ]
        .iter()
        .any(|k| hay.contains(k))
        {
            profiles.push(AppCapabilityProfile::Browser);
        }
        if [
            "figma",
            "blender",
            "gimp",
            "inkscape",
            "krita",
            "darktable",
            "kdenlive",
            "graphics",
            "2dgraphics",
            "3dgraphics",
        ]
        .iter()
        .any(|k| hay.contains(k))
        {
            profiles.push(AppCapabilityProfile::DesignCreative);
        }
        if [
            "libreoffice",
            "onlyoffice",
            "calc",
            "writer",
            "impress",
            "office",
            "spreadsheet",
            "wordprocessor",
        ]
        .iter()
        .any(|k| hay.contains(k))
        {
            profiles.push(AppCapabilityProfile::OfficeProductivity);
        }
        if [
            "obsidian", "logseq", "joplin", "notion", "anki", "zim", "notes",
        ]
        .iter()
        .any(|k| hay.contains(k))
        {
            profiles.push(AppCapabilityProfile::NotesKnowledge);
        }
        if [
            "telegram",
            "slack",
            "discord",
            "signal",
            "thunderbird",
            "element",
            "zoom",
            "instantmessaging",
            "email",
        ]
        .iter()
        .any(|k| hay.contains(k))
        {
            profiles.push(AppCapabilityProfile::Communication);
        }
        if [
            "vlc",
            "mpv",
            "obs",
            "audacity",
            "spotify",
            "ffmpeg",
            "audiovideo",
            "player",
            "recorder",
        ]
        .iter()
        .any(|k| hay.contains(k))
        {
            profiles.push(AppCapabilityProfile::MediaAudioVideo);
        }
        if [
            "dbeaver",
            "pgadmin",
            "beekeeper",
            "postman",
            "insomnia",
            "docker",
            "podman",
            "database",
            "sql",
        ]
        .iter()
        .any(|k| hay.contains(k))
        {
            profiles.push(AppCapabilityProfile::DatabaseDevTools);
        }

        profiles
    }

    /// Parses a single `.desktop` entry into a `DiscoveredApp` if valid and non-hidden.
    #[must_use]
    pub fn parse_desktop_entry(path: &Path, content: &str) -> Option<DiscoveredApp> {
        let mut in_desktop_entry = false;
        let mut name = None;
        let mut exec = None;
        let mut categories = String::new();
        let mut version = None;
        let mut hidden = false;

        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('[') && trimmed.ends_with(']') {
                in_desktop_entry = trimmed == "[Desktop Entry]";
                continue;
            }
            if !in_desktop_entry || trimmed.starts_with('#') || trimmed.is_empty() {
                continue;
            }
            if let Some((k, v)) = trimmed.split_once('=') {
                match k.trim() {
                    "Name" if name.is_none() => name = Some(v.trim().to_string()),
                    "Exec" => exec = Some(v.trim().to_string()),
                    "Categories" => categories = v.trim().to_string(),
                    "X-AppImage-Version" | "Version" => {
                        if version.is_none() {
                            version = Some(v.trim().to_string());
                        }
                    }
                    "NoDisplay" | "Hidden" if v.trim().eq_ignore_ascii_case("true") => {
                        hidden = true;
                    }
                    _ => {}
                }
            }
        }

        if hidden {
            return None;
        }
        let app_name = name?;
        let app_exec = exec.unwrap_or_default();
        let id = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown")
            .to_string();
        let profile_matches = Self::classify_desktop_entry(&id, &app_name, &app_exec, &categories);

        Some(DiscoveredApp {
            id,
            name: app_name,
            path: path.to_path_buf(),
            version,
            profile_matches,
        })
    }

    /// Scans the specified `.desktop` application directories (excluding trashed entries).
    pub async fn scan_directories(dirs: &[PathBuf]) -> Vec<DiscoveredApp> {
        let mut apps = Vec::new();
        let mut seen_ids = HashSet::new();

        for dir in dirs {
            let Ok(mut rd) = tokio::fs::read_dir(dir).await else {
                continue;
            };
            while let Ok(Some(entry)) = rd.next_entry().await {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
                    continue;
                }
                if path.to_string_lossy().contains("/Trash/") {
                    continue;
                }
                let Ok(content) = tokio::fs::read_to_string(&path).await else {
                    continue;
                };
                if let Some(app) = Self::parse_desktop_entry(&path, &content) {
                    if !app.profile_matches.is_empty() && seen_ids.insert(app.id.clone()) {
                        apps.push(app);
                    }
                }
            }
        }
        apps
    }

    #[must_use]
    pub fn candidate_desktop_dirs() -> Vec<PathBuf> {
        let mut dirs = vec![
            PathBuf::from("/usr/share/applications"),
            PathBuf::from("/usr/local/share/applications"),
            PathBuf::from("/var/lib/flatpak/exports/share/applications"),
            PathBuf::from("/var/lib/snapd/desktop/applications"),
        ];
        if let Some(home) = std::env::var_os("HOME") {
            let home_pb = PathBuf::from(home);
            dirs.push(home_pb.join(".local/share/applications"));
            dirs.push(home_pb.join(".local/share/flatpak/exports/share/applications"));
        }
        dirs
    }
}

#[async_trait]
impl AppDiscovery for LinuxAppDiscovery {
    async fn scan_installed_apps(&self) -> PlatformResult<Vec<DiscoveredApp>> {
        let dirs = Self::candidate_desktop_dirs();
        Ok(Self::scan_directories(&dirs).await)
    }

    async fn discover_companion_client(&self) -> PlatformResult<Option<CompanionClientInfo>> {
        // v1 operates via BotFather; companion desktop IPC client is deferred to v2.
        Ok(None)
    }

    async fn inspect_staged_asset(&self, path: &Path) -> PlatformResult<StagedAssetStatus> {
        let byte_size = tokio::fs::metadata(path)
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        let now = Instant::now();
        let mut guard = self
            .staged_observations
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (growing, stalled) = if let Some((prev_size, prev_time)) = guard.get(path).copied() {
            if byte_size > prev_size {
                guard.insert(path.to_path_buf(), (byte_size, now));
                (true, false)
            } else {
                let elapsed = now.duration_since(prev_time);
                (false, elapsed >= Duration::from_secs(60))
            }
        } else {
            guard.insert(path.to_path_buf(), (byte_size, now));
            (false, false)
        };

        Ok(StagedAssetStatus {
            path: path.to_path_buf(),
            byte_size,
            growing,
            stalled,
        })
    }
}
