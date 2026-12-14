//! Embedded upstream download source manifest for Dictator x86_64 guest images and STT engines.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult};

pub const EMBEDDED_SOURCES_MANIFEST_JSON: &str =
    include_str!("../../../guest/sources.manifest.json");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourcesManifest {
    pub schema_version: u32,
    pub arch: String,
    pub notes: String,
    #[serde(default)]
    pub hermes_agent: HermesAgentSource,
    pub golden_images: GoldenImagesSection,
    pub stt_engines: SttEnginesSection,
    #[serde(default)]
    pub host_runtimes: HostRuntimesSection,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HermesAgentSource {
    pub repository_url: String,
    pub installer_url: String,
    /// An explicit Hermes release. Omit to resolve the latest stable upstream release.
    pub pinned_ref: Option<String>,
    pub override_env: String,
    pub gateway_host: String,
    pub gateway_port: u32,
    pub vsock_port: u32,
    pub chat_completions_path: String,
    pub host_proxy_url: String,
    pub host_proxy_vsock_port: u32,
    pub api_server_enabled: bool,
    pub api_server_key_env: String,
}

impl Default for HermesAgentSource {
    fn default() -> Self {
        Self {
            repository_url: "https://github.com/NousResearch/hermes-agent".to_string(),
            installer_url:
                "https://raw.githubusercontent.com/NousResearch/hermes-agent/main/scripts/install.sh"
                    .to_string(),
            pinned_ref: None,
            override_env: "DICTATOR_LIBERATED_HERMES_INSTALLER_URL".to_string(),
            gateway_host: "127.0.0.1".to_string(),
            gateway_port: 8642,
            vsock_port: 8642,
            chat_completions_path: "/v1/chat/completions".to_string(),
            host_proxy_url: "http://127.0.0.1:8080/v1".to_string(),
            host_proxy_vsock_port: 8080,
            api_server_enabled: true,
            api_server_key_env: "API_SERVER_KEY".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoldenImagesSection {
    pub debian_cloud_fallback: DebianCloudFallbackSource,
    pub golden_layers: GoldenLayersSection,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DebianCloudFallbackSource {
    pub distro: String,
    pub release: String,
    pub codename: String,
    pub variant: String,
    pub format: String,
    pub image_url: String,
    pub qcow2_url: String,
    pub checksums_url: String,
    pub checksum_alg: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoldenLayersSection {
    pub self_hosted_mirror_required: bool,
    #[serde(default)]
    pub mirror_base_url: Option<String>,
    pub override_env: String,
    pub local_builder: String,
    pub layers: Vec<GoldenLayerSourceEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoldenLayerSourceEntry {
    pub layer: String,
    pub manifest: String,
    pub archive_name: String,
    pub archive_url: String,
    pub archive_sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SttEnginesSection {
    pub whisper: WhisperSource,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhisperSource {
    pub vsock_port: u32,
    pub estimated_mb: u32,
    pub min_ram_mb: u32,
    pub runtime: String,
    pub pypi_package: String,
    pub pypi_url: String,
    pub compute_type: String,
    pub default_model: WhisperModelSource,
    pub optional_models: Vec<WhisperModelSource>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhisperModelSource {
    pub id: String,
    pub huggingface_url: String,
    pub files: WhisperModelFiles,
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhisperModelFiles {
    pub model_bin: String,
    pub config_json: String,
    pub tokenizer_json: String,
    pub vocabulary_txt: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HostRuntimesSection {
    pub qemu_windows: QemuWindowsRuntimeSource,
    pub qemu_linux: QemuLinuxRuntimeSource,
    pub node_lts: NodeLtsRuntimeSource,
    pub uv: UvRuntimeSource,
    pub zstd_windows: ZstdWindowsRuntimeSource,
    pub vcredist_windows: VcRedistWindowsRuntimeSource,
    pub ffmpeg: FfmpegRuntimeSource,
}

impl Default for HostRuntimesSection {
    fn default() -> Self {
        Self {
            qemu_windows: QemuWindowsRuntimeSource::default(),
            qemu_linux: QemuLinuxRuntimeSource::default(),
            node_lts: NodeLtsRuntimeSource::default(),
            uv: UvRuntimeSource::default(),
            zstd_windows: ZstdWindowsRuntimeSource::default(),
            vcredist_windows: VcRedistWindowsRuntimeSource::default(),
            ffmpeg: FfmpegRuntimeSource::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QemuWindowsRuntimeSource {
    pub version: String,
    pub mirror_base_url: String,
    pub installer_filename: String,
    pub installer_url: String,
    pub checksum_url: String,
    pub expected_sha512: Option<String>,
    pub checksum_alg: String,
    pub silent_install_args: Vec<String>,
    pub bundled_files: Vec<String>,
    pub override_env: String,
}

impl Default for QemuWindowsRuntimeSource {
    fn default() -> Self {
        Self {
            version: "20260811".to_string(),
            mirror_base_url: "https://qemu.weilnetz.de/w64/".to_string(),
            installer_filename: "qemu-w64-setup-20260811.exe".to_string(),
            installer_url: "https://qemu.weilnetz.de/w64/2026/qemu-w64-setup-20260811.exe"
                .to_string(),
            checksum_url: "https://qemu.weilnetz.de/w64/2026/qemu-w64-setup-20260811.sha512"
                .to_string(),
            expected_sha512: Some(
                "5bcf9eed634e8575a37b74f445af41a2fe4106da512d0c30c368301d4c105037fdfab40a5287367a28a957624cddebbc8c07e16c88ab6634f554cdf3d16bf543"
                    .to_string(),
            ),
            checksum_alg: "sha512".to_string(),
            silent_install_args: vec!["/S".to_string(), "/D={install_dir}".to_string()],
            bundled_files: vec![
                "qemu-system-x86_64.exe".to_string(),
                "qemu-img.exe".to_string(),
                "share/edk2-x86_64-code.fd".to_string(),
            ],
            override_env: "DICTATOR_LIBERATED_QEMU_WINDOWS_URL".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QemuLinuxRuntimeSource {
    pub upstream_url: String,
    pub distro_install_commands: BTreeMap<String, Vec<String>>,
    pub override_env: String,
}

impl Default for QemuLinuxRuntimeSource {
    fn default() -> Self {
        let mut cmds = BTreeMap::new();
        cmds.insert(
            "pacman".to_string(),
            vec![
                "pacman".into(),
                "-S".into(),
                "--noconfirm".into(),
                "--needed".into(),
                "qemu-desktop".into(),
                "edk2-ovmf".into(),
            ],
        );
        cmds.insert(
            "apt".to_string(),
            vec![
                "apt-get".into(),
                "install".into(),
                "-y".into(),
                "qemu-system-x86".into(),
                "qemu-utils".into(),
                "ovmf".into(),
            ],
        );
        cmds.insert(
            "dnf".to_string(),
            vec![
                "dnf".into(),
                "install".into(),
                "-y".into(),
                "qemu-system-x86-core".into(),
                "qemu-img".into(),
                "edk2-ovmf".into(),
            ],
        );
        cmds.insert(
            "zypper".to_string(),
            vec![
                "zypper".into(),
                "--non-interactive".into(),
                "install".into(),
                "qemu-x86".into(),
                "qemu-tools".into(),
                "qemu-ovmf-x86_64".into(),
            ],
        );
        Self {
            upstream_url: "https://download.qemu.org/".to_string(),
            distro_install_commands: cmds,
            override_env: "DICTATOR_LIBERATED_QEMU_LINUX_PACKAGES".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NodeLtsRuntimeSource {
    pub version: String,
    pub mirror_base_url: String,
    pub checksums_url: String,
    pub checksum_alg: String,
    pub windows_archive: String,
    pub windows_url: String,
    pub linux_archive: String,
    pub linux_url: String,
    pub override_env: String,
}

impl Default for NodeLtsRuntimeSource {
    fn default() -> Self {
        Self {
            version: "22.14.0".to_string(),
            mirror_base_url: "https://nodejs.org/dist/v22.14.0/".to_string(),
            checksums_url: "https://nodejs.org/dist/v22.14.0/SHASUMS256.txt".to_string(),
            checksum_alg: "sha256".to_string(),
            windows_archive: "node-v22.14.0-win-x64.zip".to_string(),
            windows_url: "https://nodejs.org/dist/v22.14.0/node-v22.14.0-win-x64.zip".to_string(),
            linux_archive: "node-v22.14.0-linux-x64.tar.gz".to_string(),
            linux_url: "https://nodejs.org/dist/v22.14.0/node-v22.14.0-linux-x64.tar.gz".to_string(),
            override_env: "DICTATOR_LIBERATED_NODE_MIRROR_URL".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UvRuntimeSource {
    pub version: String,
    pub mirror_base_url: String,
    pub checksum_alg: String,
    pub windows_archive: String,
    pub windows_url: String,
    pub windows_checksum_url: String,
    pub linux_archive: String,
    pub linux_url: String,
    pub linux_checksum_url: String,
    pub override_env: String,
}

impl Default for UvRuntimeSource {
    fn default() -> Self {
        Self {
            version: "0.6.14".to_string(),
            mirror_base_url: "https://github.com/astral-sh/uv/releases/download/0.6.14/".to_string(),
            checksum_alg: "sha256".to_string(),
            windows_archive: "uv-x86_64-pc-windows-msvc.zip".to_string(),
            windows_url:
                "https://github.com/astral-sh/uv/releases/download/0.6.14/uv-x86_64-pc-windows-msvc.zip"
                    .to_string(),
            windows_checksum_url:
                "https://github.com/astral-sh/uv/releases/download/0.6.14/uv-x86_64-pc-windows-msvc.zip.sha256"
                    .to_string(),
            linux_archive: "uv-x86_64-unknown-linux-gnu.tar.gz".to_string(),
            linux_url:
                "https://github.com/astral-sh/uv/releases/download/0.6.14/uv-x86_64-unknown-linux-gnu.tar.gz"
                    .to_string(),
            linux_checksum_url:
                "https://github.com/astral-sh/uv/releases/download/0.6.14/uv-x86_64-unknown-linux-gnu.tar.gz.sha256"
                    .to_string(),
            override_env: "DICTATOR_LIBERATED_UV_MIRROR_URL".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ZstdWindowsRuntimeSource {
    pub version: String,
    pub mirror_base_url: String,
    pub archive_name: String,
    pub archive_url: String,
    pub checksum_url: String,
    pub expected_sha256: Option<String>,
    pub checksum_alg: String,
    pub override_env: String,
}

impl Default for ZstdWindowsRuntimeSource {
    fn default() -> Self {
        Self {
            version: "1.5.7".to_string(),
            mirror_base_url: "https://github.com/facebook/zstd/releases/download/v1.5.7/".to_string(),
            archive_name: "zstd-v1.5.7-win64.zip".to_string(),
            archive_url:
                "https://github.com/facebook/zstd/releases/download/v1.5.7/zstd-v1.5.7-win64.zip"
                    .to_string(),
            checksum_url:
                "https://github.com/facebook/zstd/releases/download/v1.5.7/zstd-v1.5.7-win64.zip.sha256"
                    .to_string(),
            expected_sha256: Some(
                "acb4e8111511749dc7a3ebedca9b04190e37a17afeb73f55d4425dbf0b90fad9".to_string(),
            ),
            checksum_alg: "sha256".to_string(),
            override_env: "DICTATOR_LIBERATED_ZSTD_WINDOWS_URL".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VcRedistWindowsRuntimeSource {
    pub download_url: String,
    pub silent_install_args: Vec<String>,
    pub override_env: String,
}

impl Default for VcRedistWindowsRuntimeSource {
    fn default() -> Self {
        Self {
            download_url: "https://aka.ms/vs/17/release/vc_redist.x64.exe".to_string(),
            silent_install_args: vec![
                "/install".to_string(),
                "/quiet".to_string(),
                "/norestart".to_string(),
            ],
            override_env: "DICTATOR_LIBERATED_VCREDIST_URL".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FfmpegRuntimeSource {
    pub releases_url: String,
    pub override_env: String,
}

impl Default for FfmpegRuntimeSource {
    fn default() -> Self {
        Self {
            releases_url: "https://github.com/BtbN/FFmpeg-Builds/releases/latest".to_string(),
            override_env: "DICTATOR_LIBERATED_FFMPEG_URL".to_string(),
        }
    }
}

/// Returns true when a git reference is empty or points to a floating branch/alias.
#[must_use]
pub fn is_floating_git_ref(git_ref: &str) -> bool {
    let normalized = git_ref.trim().to_ascii_lowercase();
    normalized.is_empty()
        || matches!(normalized.as_str(), "main" | "master" | "head" | "latest")
}

impl SourcesManifest {
    /// Validates that pinned release references in the manifest do not float on mutable branches.
    pub fn validate_pinned_refs(&self) -> CoreResult<()> {
        match self.hermes_agent.pinned_ref.as_deref() {
            Some(git_ref) if !is_floating_git_ref(git_ref) => Ok(()),
            Some(git_ref) => Err(CoreError::Config(format!(
                "hermes_agent.pinned_ref must be a concrete release tag or commit, got floating ref '{git_ref}'"
            ))),
            None => Ok(()),
        }
    }

    /// Resolves the download URL for a golden layer slug, applying an optional mirror base override.
    #[must_use]
    pub fn resolve_golden_layer_url(
        &self,
        layer_slug: &str,
        mirror_override: Option<&str>,
    ) -> Option<String> {
        let entry = self
            .golden_images
            .golden_layers
            .layers
            .iter()
            .find(|item| item.layer == layer_slug)?;
        let base = mirror_override
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .or_else(|| {
                self.golden_images
                    .golden_layers
                    .mirror_base_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
            })?
            .trim_end_matches('/');
        Some(entry.archive_url.replace("{mirror_base_url}", base))
    }
}

/// Parses, validates, and returns the embedded clean-room sources manifest.
pub fn load_embedded_sources_manifest() -> CoreResult<SourcesManifest> {
    let manifest: SourcesManifest = serde_json::from_str(EMBEDDED_SOURCES_MANIFEST_JSON)
        .map_err(|err| CoreError::Config(format!("failed to parse sources.manifest.json: {err}")))?;
    manifest.validate_pinned_refs()?;
    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_sources_manifest_parses_and_uses_https_only() {
        let manifest = load_embedded_sources_manifest().expect("embedded manifest should parse");
        assert_eq!(manifest.schema_version, 1);
        assert_eq!(manifest.arch, "x86_64");

        let debian = &manifest.golden_images.debian_cloud_fallback;
        assert!(debian.image_url.starts_with("https://cloud.debian.org/"));
        assert!(debian.qcow2_url.starts_with("https://cloud.debian.org/"));
        assert!(debian
            .checksums_url
            .starts_with("https://cloud.debian.org/"));

        assert_eq!(manifest.resolve_golden_layer_url("golden-base", None), None);
        let golden_url = manifest
            .resolve_golden_layer_url("golden-base", Some("https://cdn.example.org/dictator-liberated/"))
            .expect("golden-base layer should resolve");
        assert_eq!(
            golden_url,
            "https://cdn.example.org/dictator-liberated/golden-base-x86_64.tar.zst"
        );

        let whisper = &manifest.stt_engines.whisper;
        assert_eq!(whisper.vsock_port, 8643);
        assert!(whisper.pypi_url.starts_with("https://pypi.org/"));
        assert!(whisper
            .default_model
            .files
            .model_bin
            .starts_with("https://huggingface.co/Systran/faster-whisper-base/resolve/main/"));

        let hermes = &manifest.hermes_agent;
        assert_eq!(
            hermes.repository_url,
            "https://github.com/NousResearch/hermes-agent"
        );
        assert_eq!(
            hermes.installer_url,
            "https://raw.githubusercontent.com/NousResearch/hermes-agent/main/scripts/install.sh"
        );
        assert_eq!(hermes.pinned_ref, None);
        let defaults = HermesAgentSource::default();
        assert_eq!(hermes.pinned_ref, defaults.pinned_ref);
        assert_eq!(hermes.installer_url, defaults.installer_url);
        assert_eq!(hermes.gateway_host, "127.0.0.1");
        assert_eq!(hermes.gateway_port, 8642);
        assert_eq!(hermes.vsock_port, 8642);
        assert_eq!(hermes.chat_completions_path, "/v1/chat/completions");
        assert_eq!(hermes.host_proxy_url, "http://127.0.0.1:8080/v1");
        assert_eq!(hermes.host_proxy_vsock_port, 8080);
        assert!(hermes.api_server_enabled);
        assert_eq!(hermes.api_server_key_env, "API_SERVER_KEY");

        let runtimes = &manifest.host_runtimes;
        assert!(runtimes
            .qemu_windows
            .installer_url
            .starts_with("https://qemu.weilnetz.de/w64/"));
        assert!(runtimes
            .qemu_windows
            .checksum_url
            .starts_with("https://qemu.weilnetz.de/w64/"));
        assert_eq!(runtimes.qemu_windows.checksum_alg, "sha512");
        assert!(runtimes
            .qemu_linux
            .upstream_url
            .starts_with("https://download.qemu.org/"));
        for distro in ["pacman", "apt", "dnf", "zypper"] {
            assert!(
                runtimes.qemu_linux.distro_install_commands.contains_key(distro),
                "missing linux qemu distro command for {distro}"
            );
        }
        assert!(runtimes
            .node_lts
            .checksums_url
            .starts_with("https://nodejs.org/dist/v22.14.0/"));
        assert!(runtimes
            .node_lts
            .windows_url
            .starts_with("https://nodejs.org/dist/v22.14.0/"));
        assert!(runtimes
            .node_lts
            .linux_url
            .starts_with("https://nodejs.org/dist/v22.14.0/"));
        assert!(runtimes
            .uv
            .windows_url
            .starts_with("https://github.com/astral-sh/uv/releases/download/0.6.14/"));
        assert!(runtimes
            .uv
            .linux_url
            .starts_with("https://github.com/astral-sh/uv/releases/download/0.6.14/"));
        assert!(runtimes
            .zstd_windows
            .archive_url
            .starts_with("https://github.com/facebook/zstd/releases/download/v1.5.7/"));
        assert_eq!(
            runtimes.vcredist_windows.download_url,
            "https://aka.ms/vs/17/release/vc_redist.x64.exe"
        );
        assert_eq!(
            runtimes.ffmpeg.releases_url,
            "https://github.com/BtbN/FFmpeg-Builds/releases/latest"
        );
    }

    #[test]
    fn sources_manifest_deserializes_without_host_runtimes_section() {
        let mut raw: serde_json::Value =
            serde_json::from_str(EMBEDDED_SOURCES_MANIFEST_JSON).expect("valid json");
        raw.as_object_mut().unwrap().remove("host_runtimes");
        let parsed: SourcesManifest =
            serde_json::from_value(raw).expect("manifest without host_runtimes must still parse");
        assert_eq!(parsed.host_runtimes, HostRuntimesSection::default());
    }

    #[test]
    fn sources_manifest_deserializes_without_hermes_agent_section() {
        let mut raw: serde_json::Value =
            serde_json::from_str(EMBEDDED_SOURCES_MANIFEST_JSON).expect("valid json");
        raw.as_object_mut().unwrap().remove("hermes_agent");
        let parsed: SourcesManifest =
            serde_json::from_value(raw).expect("manifest without hermes_agent must still parse");
        assert_eq!(parsed.hermes_agent, HermesAgentSource::default());
    }

    #[test]
    fn embedded_sources_manifest_is_clean_room_compliant() {
        let lower = EMBEDDED_SOURCES_MANIFEST_JSON.to_ascii_lowercase();
        let forbidden = ["sen", "ator"].concat();
        assert!(!lower.contains(&forbidden));
        assert!(!lower.contains("telegrammessenger"));
        assert!(!lower.contains(".invalid"));
    }

    #[test]
    fn validate_pinned_refs_rejects_floating_refs_and_accepts_concrete_tags() {
        let mut manifest =
            load_embedded_sources_manifest().expect("embedded manifest should parse and validate");
        assert!(manifest.validate_pinned_refs().is_ok());

        for floating in ["main", "MAIN", "master", "HEAD", "latest", "", "   "] {
            manifest.hermes_agent.pinned_ref = Some(floating.to_string());
            assert!(
                manifest.validate_pinned_refs().is_err(),
                "expected floating ref '{floating}' to be rejected"
            );
        }

        manifest.hermes_agent.pinned_ref = None;
        assert!(manifest.validate_pinned_refs().is_ok());

        for pinned in ["v1.0.0", "v1.2.0", "a1b2c3d4e5f6"] {
            manifest.hermes_agent.pinned_ref = Some(pinned.to_string());
            assert!(
                manifest.validate_pinned_refs().is_ok(),
                "expected concrete ref '{pinned}' to be accepted"
            );
        }
    }
}
