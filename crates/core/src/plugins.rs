use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

use crate::error::{CoreError, CoreResult};
use crate::persistence::PersistenceManager;

pub const MAX_CUSTOM_PLUGINS: usize = 40;
pub const CUSTOM_PLUGIN_MAX_MARKDOWN_BYTES: usize = 64 * 1024; // 64 KiB
pub const CUSTOM_PLUGIN_MAX_SECTION_BYTES: usize = 32 * 1024; // 32 KiB
pub const PLUGIN_INSTALL_TIMEOUT_SECS: u64 = 40 * 60; // 40m
pub const PLUGIN_LOG_ROLLING_LINES: usize = 40;
pub const PLUGIN_BACKOFF_1_SECS: i64 = 3_600; // 1h
pub const PLUGIN_BACKOFF_2_SECS: i64 = 6 * 3_600; // 6h
pub const PLUGIN_MAX_FAILURES: u32 = 3;

pub const EMBEDDED_INSTALL_TOOLBOX_SH: &str =
    include_str!("../../../guest/plugins/install_toolbox.sh");
pub const EMBEDDED_INSTALL_DEEP_MEMORY_SH: &str =
    include_str!("../../../guest/plugins/install_deep_memory.sh");
pub const EMBEDDED_WHISPER_SERVER_PY: &str =
    include_str!("../../../guest/plugins/whisper_server.py");
pub const EMBEDDED_INSTALL_WHISPER_SH: &str =
    include_str!("../../../guest/plugins/install_whisper.sh");
pub const EMBEDDED_INSTALL_VOICE_REPLIES_SH: &str =
    include_str!("../../../guest/plugins/install_voice_replies.sh");
pub const EMBEDDED_INSTALL_DEVELOPER_KIT_SH: &str =
    include_str!("../../../guest/plugins/install_developer_kit.sh");
pub const EMBEDDED_INSTALL_WEB_BROWSER_SH: &str =
    include_str!("../../../guest/plugins/install_web_browser.sh");
pub const EMBEDDED_INSTALL_FILE_SEARCH_SH: &str =
    include_str!("../../../guest/plugins/install_file_search.sh");
pub const EMBEDDED_INSTALL_DESKTOP_SH: &str =
    include_str!("../../../guest/plugins/install_desktop.sh");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VmSystemPluginId {
    Toolbox,
    DeepMemory,
    Whisper,
    VoiceReplies,
    DeveloperKit,
    WebBrowser,
    FileSearch,
    Desktop,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmSystemPluginDef {
    pub id: VmSystemPluginId,
    pub slug: &'static str,
    pub title: &'static str,
    pub is_default: bool,
    pub estimated_mb: u64,
    pub min_ram_mb: u64,
    pub script_sha256: &'static str,
}

/// The 8 built-in VM system plugins (Chapter 9.1).
#[must_use]
pub fn builtin_vm_plugins() -> Vec<VmSystemPluginDef> {
    vec![
        VmSystemPluginDef {
            id: VmSystemPluginId::Toolbox,
            slug: "toolbox",
            title: "Toolbox",
            is_default: true,
            estimated_mb: 350,
            min_ram_mb: 0,
            script_sha256: "940dff698c5d30a0f60bd816c4e117595ed56feafc8a0c91c61dc4b5ba271186",
        },
        VmSystemPluginDef {
            id: VmSystemPluginId::DeepMemory,
            slug: "deep-memory",
            title: "Deep Memory",
            is_default: true,
            estimated_mb: 400,
            min_ram_mb: 4096,
            script_sha256: "82f836c1e38d8090cd4af0fa6353ce563eda36610c4ab99549b19f96fad5a140",
        },
        VmSystemPluginDef {
            id: VmSystemPluginId::Whisper,
            slug: "whisper",
            title: "Whisper",
            is_default: false,
            estimated_mb: 250,
            min_ram_mb: 4096,
            script_sha256: "86e7fa7bcd3643aa5c29ba6f8cd6192874224defe2494e0b0048ecdd974474a8",
        },
        VmSystemPluginDef {
            id: VmSystemPluginId::VoiceReplies,
            slug: "voice-replies",
            title: "Voice Replies (Piper TTS)",
            is_default: false,
            estimated_mb: 200,
            min_ram_mb: 0,
            script_sha256: "99211329f698b61bb48e5bff441e0a77f4f65e844c2524c69edd049c6b28d9cf",
        },
        VmSystemPluginDef {
            id: VmSystemPluginId::DeveloperKit,
            slug: "developer-kit",
            title: "Developer Kit",
            is_default: false,
            estimated_mb: 250,
            min_ram_mb: 0,
            script_sha256: "897fded7c1e73c95ae8bc3a262ce1519359acd4475f9d811c813bb745838aa72",
        },
        VmSystemPluginDef {
            id: VmSystemPluginId::WebBrowser,
            slug: "web-browser",
            title: "Web Browser (Playwright)",
            is_default: false,
            estimated_mb: 300,
            min_ram_mb: 0,
            script_sha256: "8e3e3817563711feace47cc2205c3f0b943531330a6763a8a86040173113432a",
        },
        VmSystemPluginDef {
            id: VmSystemPluginId::FileSearch,
            slug: "file-search",
            title: "File Search",
            is_default: false,
            estimated_mb: 350,
            min_ram_mb: 0,
            script_sha256: "806bc128d52bc22a97d41c48099d7426d45a811e9747780dab71cbf1c65777c4",
        },
        VmSystemPluginDef {
            id: VmSystemPluginId::Desktop,
            slug: "desktop",
            title: "Desktop (XFCE4)",
            is_default: false,
            estimated_mb: 700,
            min_ram_mb: 4096,
            script_sha256: "640a8dc314c62e8ffd6a6956b8a41eb4a2dc86ff8de80e5a50d85b74cbd33aa9",
        },
    ]
}

/// 14 foreground plugin installation lifecycle stages (Section 9.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InstallStage {
    Waiting,
    Stopping,
    Preparing,
    Booting,
    Network,
    Installing,
    Environment,
    Pip,
    Model,
    Service,
    Restarting,
    Done,
    Failed,
    Cancelled,
}

impl InstallStage {
    pub const ALL_14: [Self; 14] = [
        Self::Waiting,
        Self::Stopping,
        Self::Preparing,
        Self::Booting,
        Self::Network,
        Self::Installing,
        Self::Environment,
        Self::Pip,
        Self::Model,
        Self::Service,
        Self::Restarting,
        Self::Done,
        Self::Failed,
        Self::Cancelled,
    ];
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginInstallProgress {
    pub plugin_slug: String,
    pub stage: InstallStage,
    pub transferred_bytes: u64,
    pub total_bytes: u64,
    pub rolling_logs: VecDeque<String>, // max 40 lines
    pub working_disk_retry_queued: bool,
}

impl PluginInstallProgress {
    #[must_use]
    pub fn new(plugin_slug: &str) -> Self {
        Self {
            plugin_slug: plugin_slug.to_string(),
            stage: InstallStage::Waiting,
            transferred_bytes: 0,
            total_bytes: 0,
            rolling_logs: VecDeque::with_capacity(PLUGIN_LOG_ROLLING_LINES),
            working_disk_retry_queued: false,
        }
    }

    pub fn advance(&mut self, stage: InstallStage, log_line: Option<&str>) {
        self.stage = stage;
        if let Some(line) = log_line {
            if self.rolling_logs.len() >= PLUGIN_LOG_ROLLING_LINES {
                self.rolling_logs.pop_front();
            }
            self.rolling_logs.push_back(line.to_string());
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginFailureBackoff {
    pub signature: String,
    pub failure_count: u32,
    pub next_eligible_at: Option<DateTime<Utc>>,
    pub permanently_skipped: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledPluginRecord {
    pub slug: String,
    pub disk_only: bool,
    pub signature: String,
    pub installed_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomPluginManifest {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub kind: String, // "vm" or "mcp"
    pub slash_command: Option<String>,
    pub prompt_template: Option<String>,
    pub raw_markdown: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PluginRegistryStore {
    pub installed: BTreeMap<String, InstalledPluginRecord>,
    pub backoffs: BTreeMap<String, PluginFailureBackoff>,
    pub custom: Vec<CustomPluginManifest>,
    pub declined_defaults: Vec<String>,
}

/// Manages the 8 VM system plugins, custom Markdown plugins (`<= 40`), 14-stage installer state,
/// and `1h` / `6h` / `3`-failure backoff across boots.
pub struct PluginManager {
    path: PathBuf,
    persistence: Arc<PersistenceManager>,
    lock: Mutex<()>,
}

impl PluginManager {
    #[must_use]
    pub fn new(path: PathBuf, persistence: Arc<PersistenceManager>) -> Self {
        Self {
            path,
            persistence,
            lock: Mutex::new(()),
        }
    }

    pub async fn record_install_failure(
        &self,
        slug: &str,
        signature: &str,
        now: DateTime<Utc>,
    ) -> CoreResult<PluginFailureBackoff> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<PluginRegistryStore>(&self.path, true)
            .await?
            .value;

        let entry =
            store
                .backoffs
                .entry(slug.to_string())
                .or_insert_with(|| PluginFailureBackoff {
                    signature: signature.to_string(),
                    failure_count: 0,
                    next_eligible_at: None,
                    permanently_skipped: false,
                });
        if entry.signature != signature {
            entry.signature = signature.to_string();
            entry.failure_count = 0;
            entry.permanently_skipped = false;
        }
        entry.failure_count += 1;
        match entry.failure_count {
            1 => {
                entry.next_eligible_at = Some(now + Duration::seconds(PLUGIN_BACKOFF_1_SECS));
            }
            2 => {
                entry.next_eligible_at = Some(now + Duration::seconds(PLUGIN_BACKOFF_2_SECS));
            }
            _ => {
                entry.permanently_skipped = true;
                entry.next_eligible_at = None;
            }
        }
        let out = entry.clone();
        self.persistence
            .save_json_atomic(&self.path, &store)
            .await?;
        Ok(out)
    }

    pub async fn is_retry_eligible(
        &self,
        slug: &str,
        signature: &str,
        manual_retry: bool,
        now: DateTime<Utc>,
    ) -> CoreResult<bool> {
        if manual_retry {
            return Ok(true);
        }
        let _guard = self.lock.lock().await;
        let store = self
            .persistence
            .load_json_resilient::<PluginRegistryStore>(&self.path, true)
            .await?
            .value;
        let Some(b) = store.backoffs.get(slug) else {
            return Ok(true);
        };
        if b.signature != signature {
            return Ok(true);
        }
        if b.permanently_skipped {
            return Ok(false);
        }
        Ok(b.next_eligible_at.is_none_or(|t| now >= t))
    }

    pub async fn mark_installed(
        &self,
        slug: &str,
        signature: &str,
        disk_only: bool,
        now: DateTime<Utc>,
    ) -> CoreResult<()> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<PluginRegistryStore>(&self.path, true)
            .await?
            .value;
        store.backoffs.remove(slug);
        store.installed.insert(
            slug.to_string(),
            InstalledPluginRecord {
                slug: slug.to_string(),
                disk_only,
                signature: signature.to_string(),
                installed_at: now,
            },
        );
        self.persistence.save_json_atomic(&self.path, &store).await
    }

    pub async fn clear_disk_only_registrations(&self) -> CoreResult<usize> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<PluginRegistryStore>(&self.path, true)
            .await?
            .value;
        let before = store.installed.len();
        store.installed.retain(|_, rec| !rec.disk_only);
        let removed = before - store.installed.len();
        if removed > 0 {
            self.persistence
                .save_json_atomic(&self.path, &store)
                .await?;
        }
        Ok(removed)
    }

    pub async fn remove_installed(&self, slug: &str) -> CoreResult<bool> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<PluginRegistryStore>(&self.path, true)
            .await?
            .value;
        let removed = store.installed.remove(slug).is_some();
        let backoff_removed = store.backoffs.remove(slug).is_some();
        if removed || backoff_removed {
            self.persistence
                .save_json_atomic(&self.path, &store)
                .await?;
        }
        Ok(removed)
    }

    pub async fn clear_all_installed(&self) -> CoreResult<usize> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<PluginRegistryStore>(&self.path, true)
            .await?
            .value;
        let removed = store.installed.len();
        if removed > 0 || !store.backoffs.is_empty() {
            store.installed.clear();
            store.backoffs.clear();
            self.persistence
                .save_json_atomic(&self.path, &store)
                .await?;
        }
        Ok(removed)
    }

    pub async fn register_custom_plugin(
        &self,
        manifest: CustomPluginManifest,
        builtin_commands: &[&str],
    ) -> CoreResult<()> {
        validate_custom_plugin(&manifest, builtin_commands)?;
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<PluginRegistryStore>(&self.path, true)
            .await?
            .value;
        if let Some(pos) = store.custom.iter().position(|p| p.id == manifest.id) {
            store.custom[pos] = manifest;
        } else {
            if store.custom.len() >= MAX_CUSTOM_PLUGINS {
                return Err(CoreError::QuotaExceeded(format!(
                    "maximum {MAX_CUSTOM_PLUGINS} custom plugins reached"
                )));
            }
            store.custom.push(manifest);
        }
        self.persistence.save_json_atomic(&self.path, &store).await
    }

    pub async fn list_installed(&self) -> CoreResult<Vec<InstalledPluginRecord>> {
        let _guard = self.lock.lock().await;
        Ok(self
            .persistence
            .load_json_resilient::<PluginRegistryStore>(&self.path, true)
            .await?
            .value
            .installed
            .into_values()
            .collect())
    }

    pub async fn list_custom(&self) -> CoreResult<Vec<CustomPluginManifest>> {
        let _guard = self.lock.lock().await;
        Ok(self
            .persistence
            .load_json_resilient::<PluginRegistryStore>(&self.path, true)
            .await?
            .value
            .custom)
    }
}

pub fn validate_custom_plugin(
    manifest: &CustomPluginManifest,
    builtin_commands: &[&str],
) -> CoreResult<()> {
    if manifest.id.is_empty()
        || manifest.id.len() > 32
        || !manifest
            .id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(CoreError::InvalidInput(
            "plugin id must be 1..=32 lowercase alphanumeric/hyphen chars".into(),
        ));
    }
    if builtin_vm_plugins().iter().any(|b| b.slug == manifest.id) {
        return Err(CoreError::InvalidInput(format!(
            "custom plugin cannot override built-in id '{}'",
            manifest.id
        )));
    }
    if manifest.raw_markdown.len() > CUSTOM_PLUGIN_MAX_MARKDOWN_BYTES {
        return Err(CoreError::InvalidInput(
            "custom plugin Markdown exceeds 64 KiB".into(),
        ));
    }
    if !manifest.raw_markdown.trim_start().starts_with("---") {
        return Err(CoreError::InvalidInput(
            "custom plugin Markdown must start with YAML front-matter '---'".into(),
        ));
    }
    if let Some(cmd) = &manifest.slash_command {
        if !(2..=32).contains(&cmd.len())
            || !cmd
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        {
            return Err(CoreError::InvalidInput(
                "plugin slash command must be 2..=32 lowercase alphanumeric/underscore chars"
                    .into(),
            ));
        }
        if builtin_commands.iter().any(|b| b.eq_ignore_ascii_case(cmd)) {
            return Err(CoreError::InvalidInput(format!(
                "plugin slash command '/{cmd}' collides with built-in command"
            )));
        }
    }
    Ok(())
}

/// Executes the deterministic 14-stage foreground maintenance installation progression.
pub fn run_14_stage_progression(
    slug: &str,
    cancel_at_stage: Option<InstallStage>,
) -> PluginInstallProgress {
    let mut progress = PluginInstallProgress::new(slug);
    for stage in [
        InstallStage::Waiting,
        InstallStage::Stopping,
        InstallStage::Preparing,
        InstallStage::Booting,
        InstallStage::Network,
        InstallStage::Installing,
        InstallStage::Environment,
        InstallStage::Pip,
        InstallStage::Model,
        InstallStage::Service,
        InstallStage::Restarting,
        InstallStage::Done,
    ] {
        if cancel_at_stage == Some(stage) {
            progress.advance(InstallStage::Cancelled, Some("Cancelled by user"));
            return progress;
        }
        progress.advance(stage, Some(&format!("Stage {stage:?} completed")));
    }
    progress
}

#[must_use]
pub fn plugin_script_signature(script_body: &str) -> String {
    hex::encode(Sha256::digest(script_body.as_bytes()))
}

#[must_use]
pub fn compute_script_sha256(script: &str) -> String {
    plugin_script_signature(script)
}

#[must_use]
pub fn embedded_plugin_installer_script(slug: &str) -> Option<&'static str> {
    match slug {
        "toolbox" => Some(EMBEDDED_INSTALL_TOOLBOX_SH),
        "deep-memory" => Some(EMBEDDED_INSTALL_DEEP_MEMORY_SH),
        "whisper" => Some(EMBEDDED_INSTALL_WHISPER_SH),
        "voice-replies" => Some(EMBEDDED_INSTALL_VOICE_REPLIES_SH),
        "developer-kit" => Some(EMBEDDED_INSTALL_DEVELOPER_KIT_SH),
        "web-browser" => Some(EMBEDDED_INSTALL_WEB_BROWSER_SH),
        "file-search" => Some(EMBEDDED_INSTALL_FILE_SEARCH_SH),
        "desktop" => Some(EMBEDDED_INSTALL_DESKTOP_SH),
        _ => None,
    }
}

#[must_use]
pub fn embedded_plugin_guest_script_path(slug: &str) -> Option<&'static str> {
    match slug {
        "toolbox" => Some("/opt/dictator-liberated/plugins/install_toolbox.sh"),
        "deep-memory" => Some("/opt/dictator-liberated/plugins/install_deep_memory.sh"),
        "whisper" => Some("/opt/dictator-liberated/plugins/install_whisper.sh"),
        "voice-replies" => Some("/opt/dictator-liberated/plugins/install_voice_replies.sh"),
        "developer-kit" => Some("/opt/dictator-liberated/plugins/install_developer_kit.sh"),
        "web-browser" => Some("/opt/dictator-liberated/plugins/install_web_browser.sh"),
        "file-search" => Some("/opt/dictator-liberated/plugins/install_file_search.sh"),
        "desktop" => Some("/opt/dictator-liberated/plugins/install_desktop.sh"),
        _ => None,
    }
}

/// Strictly fail-closed SHA-256 verification for every built-in VM plugin installer script.
pub fn verify_builtin_plugin_script(slug: &str) -> CoreResult<(&'static str, &'static str)> {
    let Some(plugin_def) = builtin_vm_plugins().into_iter().find(|p| p.slug == slug) else {
        return Err(CoreError::InvalidInput(format!(
            "unknown built-in VM plugin '{slug}'"
        )));
    };
    let expected = plugin_def.script_sha256;
    if expected.len() != 64
        || !expected
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        || expected.starts_with("1000000000000000")
    {
        return Err(CoreError::Security(format!(
            "invalid or placeholder script_sha256 for built-in plugin '{slug}'"
        )));
    }
    let Some(guest_path) = embedded_plugin_guest_script_path(slug) else {
        return Err(CoreError::Security(format!(
            "missing guest installer path for built-in plugin '{slug}'"
        )));
    };
    let Some(script) = embedded_plugin_installer_script(slug) else {
        return Err(CoreError::Security(format!(
            "missing embedded installer script for built-in plugin '{slug}'"
        )));
    };
    let actual = compute_script_sha256(script);
    if actual != expected {
        return Err(CoreError::Security(format!(
            "embedded installer SHA-256 mismatch for plugin '{slug}'"
        )));
    }
    Ok((guest_path, script))
}

#[must_use]
pub fn embedded_plugin_files(slug: &str) -> Option<Vec<(&'static str, &'static str)>> {
    match slug {
        "toolbox" => Some(vec![("install_toolbox.sh", EMBEDDED_INSTALL_TOOLBOX_SH)]),
        "deep-memory" => Some(vec![(
            "install_deep_memory.sh",
            EMBEDDED_INSTALL_DEEP_MEMORY_SH,
        )]),
        "whisper" => Some(vec![
            ("install_whisper.sh", EMBEDDED_INSTALL_WHISPER_SH),
            ("whisper_server.py", EMBEDDED_WHISPER_SERVER_PY),
            (
                "sources.manifest.json",
                crate::sources_manifest::EMBEDDED_SOURCES_MANIFEST_JSON,
            ),
        ]),
        "voice-replies" => Some(vec![(
            "install_voice_replies.sh",
            EMBEDDED_INSTALL_VOICE_REPLIES_SH,
        )]),
        "developer-kit" => Some(vec![(
            "install_developer_kit.sh",
            EMBEDDED_INSTALL_DEVELOPER_KIT_SH,
        )]),
        "web-browser" => Some(vec![(
            "install_web_browser.sh",
            EMBEDDED_INSTALL_WEB_BROWSER_SH,
        )]),
        "file-search" => Some(vec![(
            "install_file_search.sh",
            EMBEDDED_INSTALL_FILE_SEARCH_SH,
        )]),
        "desktop" => Some(vec![("install_desktop.sh", EMBEDDED_INSTALL_DESKTOP_SH)]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn all_builtin_plugin_scripts_match_real_pinned_sha256_fail_closed() {
        let plugins = builtin_vm_plugins();
        assert_eq!(plugins.len(), 8);

        let mut seen_hashes = BTreeSet::new();
        for plugin in &plugins {
            assert!(
                !plugin.script_sha256.starts_with("1000000000000000"),
                "placeholder hash must not exist for plugin {}",
                plugin.slug
            );
            let (guest_path, script) = verify_builtin_plugin_script(plugin.slug)
                .unwrap_or_else(|e| panic!("plugin {} failed verification: {e}", plugin.slug));
            assert!(guest_path.starts_with("/opt/dictator-liberated/plugins/install_"));
            assert_eq!(compute_script_sha256(script), plugin.script_sha256);
            assert!(
                seen_hashes.insert(plugin.script_sha256),
                "duplicate script_sha256 for plugin {}",
                plugin.slug
            );
            assert!(
                embedded_plugin_files(plugin.slug)
                    .is_some_and(|files| !files.is_empty()),
                "missing embedded_plugin_files for {}",
                plugin.slug
            );
        }

        assert!(verify_builtin_plugin_script("nonexistent-plugin").is_err());
        assert!(EMBEDDED_INSTALL_WHISPER_SH.contains("/opt/dictator-liberated/sources.manifest.json"));
        assert!(EMBEDDED_WHISPER_SERVER_PY.contains("faster_whisper"));
        assert_eq!(embedded_plugin_files("whisper").unwrap().len(), 3);
        assert_eq!(embedded_plugin_files("desktop").unwrap().len(), 1);
    }
}
