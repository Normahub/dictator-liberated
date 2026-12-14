use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dictator_liberated_platform_common::{
    EphemeralHttpClient, EphemeralHttpRequest, HttpMethod, PackageVerifier, RelocationAndUpdater,
    RelocationState, VerifiedPackageMetadata,
};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::config::HarnessConfig;
use crate::error::{CoreError, CoreResult};
use crate::vm::VmPhase;

pub const APPCAST_POLL_INTERVAL_SECS: u64 = 6 * 3600; // 6 hours
pub const APPCAST_TIMEOUT_MS: u64 = 60_000;
pub const MAX_INSTALL_ATTEMPTS_PER_BUILD: u32 = 2;
pub const STALLED_RECHECK_SECS: u64 = 300; // 5m
pub const FAILED_RECHECK_SECS: u64 = 900; // 15m

pub const DEFAULT_GITHUB_RELEASES_API_URL: &str =
    "https://api.github.com/repos/Normahub/dictator-liberated/releases/latest";
pub const DEFAULT_GITHUB_RELEASES_PAGE_URL: &str =
    "https://github.com/Normahub/dictator-liberated/releases/latest";
pub const GITHUB_RELEASES_API_ENV: &str = "DICTATOR_LIBERATED_RELEASES_API_URL";

const RELEASE_DOWNLOAD_TIMEOUT_MS: u64 = 300_000;
const RELEASE_CHECKSUM_TIMEOUT_MS: u64 = 30_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UpdateInstallStrategy {
    WindowsNsisExe,
    WindowsMsi,
    LinuxAptDeb,
    LinuxDnfRpm,
    ManualReleasePage,
}

impl UpdateInstallStrategy {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::WindowsNsisExe => "windows-exe",
            Self::WindowsMsi => "windows-msi",
            Self::LinuxAptDeb => "linux-deb",
            Self::LinuxDnfRpm => "linux-rpm",
            Self::ManualReleasePage => "manual-release-page",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub digest: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubRelease {
    pub tag_name: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub html_url: String,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub assets: Vec<GitHubReleaseAsset>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredReleaseUpdate {
    pub version: String,
    pub tag_name: String,
    pub release_notes: String,
    pub release_url: String,
    pub asset_name: Option<String>,
    pub asset_url: Option<String>,
    pub asset_size: Option<u64>,
    pub checksum_url: Option<String>,
    pub expected_sha256: Option<String>,
    pub strategy: UpdateInstallStrategy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateLaunchOutcome {
    ExitToComplete,
    InstalledRestartRecommended,
    OpenedReleasePage,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppcastItem {
    pub version: String,
    pub build_number: u64,
    pub download_url: String,
    pub os: String,
    pub arch: String,
    pub dsa_signature: Option<String>,
    pub ed25519_signature: Option<String>,
    pub forbidden: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AppUpdateState {
    Idle,
    Available(AppcastItem),
    Verifying {
        build_number: u64,
    },
    Ready {
        item: AppcastItem,
        archive_path: PathBuf,
    },
    Installing {
        build_number: u64,
        attempt: u32,
    },
    Failed {
        reason: String,
        blocked_build: Option<u64>,
        retry_after_secs: u64,
    },
}

/// Host application self-update state machine (`6h` appcast via `EphemeralHttpClient` in v1,
/// DSA-SHA1 + Ed25519 verification, max 2 attempts/build, swap deferral, detached swapper).
pub struct AppUpdateManager {
    http_client: Arc<dyn EphemeralHttpClient>,
    package_verifier: Arc<dyn PackageVerifier>,
    relocation: Arc<dyn RelocationAndUpdater>,
    dsa_pub: Vec<u8>,
    ed25519_pub: Vec<u8>,

    state: Mutex<AppUpdateState>,
    verifying_builds: Mutex<HashSet<u64>>,
    attempts_per_build: Mutex<HashMap<u64, u32>>,
    download_bytes: Mutex<(u64, u64)>,
    discovered_release: Mutex<Option<DiscoveredReleaseUpdate>>,
    last_error: Mutex<Option<String>>,
}

impl AppUpdateManager {
    #[must_use]
    pub fn new(
        http_client: Arc<dyn EphemeralHttpClient>,
        package_verifier: Arc<dyn PackageVerifier>,
        relocation: Arc<dyn RelocationAndUpdater>,
        dsa_pub: Vec<u8>,
        ed25519_pub: Vec<u8>,
    ) -> Self {
        Self {
            http_client,
            package_verifier,
            relocation,
            dsa_pub,
            ed25519_pub,
            state: Mutex::new(AppUpdateState::Idle),
            verifying_builds: Mutex::new(HashSet::new()),
            attempts_per_build: Mutex::new(HashMap::new()),
            download_bytes: Mutex::new((0, 0)),
            discovered_release: Mutex::new(None),
            last_error: Mutex::new(None),
        }
    }

    pub async fn state(&self) -> AppUpdateState {
        self.state.lock().await.clone()
    }

    pub async fn discovered_release(&self) -> Option<DiscoveredReleaseUpdate> {
        self.discovered_release.lock().await.clone()
    }

    pub async fn download_progress_percent(&self) -> Option<u8> {
        let (received, total) = *self.download_bytes.lock().await;
        if total == 0 {
            return None;
        }
        Some(((received.saturating_mul(100)) / total).min(100) as u8)
    }

    pub async fn last_error(&self) -> Option<String> {
        self.last_error.lock().await.clone()
    }

    async fn record_failure(&self, reason: &str) {
        *self.last_error.lock().await = Some(reason.to_string());
        *self.state.lock().await = AppUpdateState::Failed {
            reason: reason.to_string(),
            blocked_build: None,
            retry_after_secs: FAILED_RECHECK_SECS,
        };
    }

    #[must_use]
    pub fn is_enabled_for_build(config: &HarnessConfig) -> bool {
        config.build_number > 1
    }

    /// Evaluates whether swapping/restarting for an update must be deferred right now.
    #[must_use]
    pub fn should_defer_swap(
        vm_phase: VmPhase,
        is_dictating: bool,
        is_answering: bool,
        update_locked: bool,
    ) -> bool {
        matches!(
            vm_phase,
            VmPhase::Provisioning | VmPhase::InstallingPlugin | VmPhase::Starting
        ) || is_dictating
            || is_answering
            || update_locked
    }

    /// Fetches appcast XML over host `EphemeralHttpClient` (`60s` timeout) and selects the newest valid item.
    pub async fn check_appcast(
        &self,
        config: &HarnessConfig,
        appcast_url: &str,
        target_os: &str,
        target_arch: &str,
    ) -> CoreResult<Option<AppcastItem>> {
        if !Self::is_enabled_for_build(config) {
            return Ok(None);
        }

        let req = EphemeralHttpRequest {
            method: HttpMethod::Get,
            url: appcast_url.to_string(),
            headers: BTreeMap::new(),
            body: Vec::new(),
            timeout_ms: APPCAST_TIMEOUT_MS,
            follow_redirects: true,
            verify_remote_ip_within_ms: Some(3_000),
        };
        let resp = self.http_client.send_request(req).await?;
        if resp.status != 200 {
            let msg = format!("appcast HTTP {}", resp.status);
            *self.state.lock().await = AppUpdateState::Failed {
                reason: msg.clone(),
                blocked_build: None,
                retry_after_secs: FAILED_RECHECK_SECS,
            };
            return Err(CoreError::Update(msg));
        }

        let xml = String::from_utf8(resp.body)
            .map_err(|e| CoreError::Update(format!("invalid UTF-8 in appcast: {e}")))?;

        let selected = self
            .process_appcast_xml(&xml, config.build_number, target_os, target_arch)
            .await?;
        Ok(selected)
    }

    pub async fn process_appcast_xml(
        &self,
        xml: &str,
        current_build: u64,
        target_os: &str,
        target_arch: &str,
    ) -> CoreResult<Option<AppcastItem>> {
        let has_ed25519 = !self.ed25519_pub.is_empty();
        let items = parse_appcast_xml(xml, current_build, target_os, target_arch, has_ed25519);
        let newest = items.into_iter().max_by_key(|i| i.build_number);
        if let Some(item) = newest {
            let attempts = self
                .attempts_per_build
                .lock()
                .await
                .get(&item.build_number)
                .copied()
                .unwrap_or(0);
            if attempts >= MAX_INSTALL_ATTEMPTS_PER_BUILD {
                *self.state.lock().await = AppUpdateState::Failed {
                    reason: format!(
                        "build {} exceeded max {} install attempts",
                        item.build_number, MAX_INSTALL_ATTEMPTS_PER_BUILD
                    ),
                    blocked_build: Some(item.build_number),
                    retry_after_secs: FAILED_RECHECK_SECS,
                };
                return Ok(None);
            }
            *self.state.lock().await = AppUpdateState::Available(item.clone());
            Ok(Some(item))
        } else {
            *self.state.lock().await = AppUpdateState::Idle;
            Ok(None)
        }
    }

    pub async fn record_download_progress(&self, bytes_received: u64, total_bytes: u64) {
        *self.download_bytes.lock().await = (bytes_received, total_bytes);
    }

    pub async fn verify_staged_archive(
        &self,
        config: &HarnessConfig,
        item: &AppcastItem,
        archive_path: &Path,
        unpacked_dir: &Path,
    ) -> CoreResult<VerifiedPackageMetadata> {
        {
            let mut verifying = self.verifying_builds.lock().await;
            if !verifying.insert(item.build_number) {
                return Err(CoreError::Update(format!(
                    "verification already in progress for build {}",
                    item.build_number
                )));
            }
        }
        *self.state.lock().await = AppUpdateState::Verifying {
            build_number: item.build_number,
        };

        let verify_res = async {
            let sig_meta = self
                .package_verifier
                .verify_archive_signatures(archive_path, &self.dsa_pub, &self.ed25519_pub)
                .await?;
            let unpacked_meta = self
                .package_verifier
                .inspect_unpacked_package(unpacked_dir)
                .await?;

            if unpacked_meta.app_id != config.app_id {
                return Err(CoreError::Security(format!(
                    "unpacked app_id '{}' != expected '{}'",
                    unpacked_meta.app_id, config.app_id
                )));
            }
            if unpacked_meta.build_number != item.build_number
                || sig_meta.build_number != item.build_number
            {
                return Err(CoreError::Security(format!(
                    "build number mismatch: expected {}, got {}/{}",
                    item.build_number, sig_meta.build_number, unpacked_meta.build_number
                )));
            }
            Ok(unpacked_meta)
        }
        .await;

        self.verifying_builds
            .lock()
            .await
            .remove(&item.build_number);

        match verify_res {
            Ok(meta) => {
                *self.state.lock().await = AppUpdateState::Ready {
                    item: item.clone(),
                    archive_path: archive_path.to_path_buf(),
                };
                Ok(meta)
            }
            Err(e) => {
                *self.state.lock().await = AppUpdateState::Failed {
                    reason: e.to_string(),
                    blocked_build: None,
                    retry_after_secs: FAILED_RECHECK_SECS,
                };
                Err(e)
            }
        }
    }

    /// Attempts atomic relocation-checked install & swapper launch (max 2 attempts per build; defers if busy).
    #[allow(clippy::too_many_arguments)]
    pub async fn install_and_swap(
        &self,
        item: &AppcastItem,
        current_install_dir: &Path,
        staged_dir: &Path,
        vm_phase: VmPhase,
        is_dictating: bool,
        is_answering: bool,
        update_locked: bool,
    ) -> CoreResult<bool> {
        if Self::should_defer_swap(vm_phase, is_dictating, is_answering, update_locked) {
            return Ok(false);
        }

        let attempt = {
            let mut map = self.attempts_per_build.lock().await;
            let entry = map.entry(item.build_number).or_insert(0);
            if *entry >= MAX_INSTALL_ATTEMPTS_PER_BUILD {
                *self.state.lock().await = AppUpdateState::Failed {
                    reason: format!(
                        "max {MAX_INSTALL_ATTEMPTS_PER_BUILD} install attempts exhausted for build {}",
                        item.build_number
                    ),
                    blocked_build: Some(item.build_number),
                    retry_after_secs: FAILED_RECHECK_SECS,
                };
                return Err(CoreError::Update(
                    "max install attempts exhausted for build".into(),
                ));
            }
            *entry += 1;
            *entry
        };

        *self.state.lock().await = AppUpdateState::Installing {
            build_number: item.build_number,
            attempt,
        };

        let target_install_dir = match self.relocation.detect_quarantine_or_readonly().await? {
            RelocationState::InPlace => current_install_dir.to_path_buf(),
            RelocationState::QuarantinedOrReadOnly {
                mount_path,
                original_install_dir,
            } => {
                let Some(orig) = original_install_dir else {
                    let msg = format!(
                        "cannot self-update from read-only/quarantined mount {}",
                        mount_path.display()
                    );
                    *self.state.lock().await = AppUpdateState::Failed {
                        reason: msg.clone(),
                        blocked_build: None,
                        retry_after_secs: FAILED_RECHECK_SECS,
                    };
                    return Err(CoreError::Update(msg));
                };
                orig
            }
        };

        self.relocation
            .verify_install_writable(&target_install_dir)
            .await?;
        self.relocation.clear_quarantine_markers(staged_dir).await?;
        self.relocation
            .spawn_detached_swapper(std::process::id(), &target_install_dir, staged_dir)
            .await?;

        Ok(true)
    }

    /// Checks GitHub Releases API for a newer semver release without gating on `build_number > 1`.
    pub async fn check_github_release(
        &self,
        current_version: &str,
        api_url: &str,
        os: &str,
        arch: &str,
    ) -> CoreResult<Option<DiscoveredReleaseUpdate>> {
        let mut headers = BTreeMap::new();
        headers.insert("Accept".to_string(), "application/vnd.github+json".to_string());
        headers.insert(
            "User-Agent".to_string(),
            format!("Dictator/{}", current_version.trim()),
        );

        let req = EphemeralHttpRequest {
            method: HttpMethod::Get,
            url: api_url.to_string(),
            headers,
            body: Vec::new(),
            timeout_ms: APPCAST_TIMEOUT_MS,
            follow_redirects: true,
            verify_remote_ip_within_ms: Some(3_000),
        };

        let resp = match self.http_client.send_request(req).await {
            Ok(resp) => resp,
            Err(e) => {
                let msg = format!("GitHub release check failed: {e}");
                tracing::warn!(target: "app_update", api_url = %api_url, "{msg}");
                self.record_failure(&msg).await;
                return Err(CoreError::Update(msg));
            }
        };

        if resp.status != 200 {
            let msg = format!("GitHub release check HTTP {}", resp.status);
            tracing::warn!(target: "app_update", api_url = %api_url, status = resp.status, "{msg}");
            self.record_failure(&msg).await;
            return Err(CoreError::Update(msg));
        }

        let release: GitHubRelease = match serde_json::from_slice(&resp.body) {
            Ok(rel) => rel,
            Err(e) => {
                let msg = format!("invalid GitHub release JSON: {e}");
                tracing::warn!(target: "app_update", api_url = %api_url, "{msg}");
                self.record_failure(&msg).await;
                return Err(CoreError::Update(msg));
            }
        };

        if release.draft
            || release.prerelease
            || !is_newer_semver(current_version, &release.tag_name)
        {
            *self.state.lock().await = AppUpdateState::Idle;
            *self.discovered_release.lock().await = None;
            *self.last_error.lock().await = None;
            return Ok(None);
        }

        let preferred = if os.eq_ignore_ascii_case(std::env::consts::OS)
            && arch.eq_ignore_ascii_case(std::env::consts::ARCH)
        {
            detect_install_strategy()
        } else {
            detect_install_strategy_from(os, arch, None, false, false)
        };

        let info = select_release_asset(&release, os, arch, preferred);
        let item = AppcastItem {
            version: info.version.clone(),
            build_number: semver_to_build_number(&info.version),
            download_url: info
                .asset_url
                .clone()
                .unwrap_or_else(|| info.release_url.clone()),
            os: os.to_string(),
            arch: arch.to_string(),
            dsa_signature: None,
            ed25519_signature: None,
            forbidden: false,
        };

        *self.state.lock().await = AppUpdateState::Available(item);
        *self.discovered_release.lock().await = Some(info.clone());
        *self.last_error.lock().await = None;
        *self.download_bytes.lock().await = (0, 0);

        Ok(Some(info))
    }

    /// Streams the discovered release asset to `dest_dir`, strictly verifying SHA-256 when available.
    pub async fn download_and_verify_release(&self, dest_dir: &Path) -> CoreResult<PathBuf> {
        let info = match self.discovered_release.lock().await.clone() {
            Some(info) => info,
            None => {
                let msg = "no discovered release available to download".to_string();
                self.record_failure(&msg).await;
                return Err(CoreError::Update(msg));
            }
        };

        let (asset_name, asset_url) = match (info.asset_name.clone(), info.asset_url.clone()) {
            (Some(name), Some(url)) if !name.trim().is_empty() && !url.trim().is_empty() => {
                (name, url)
            }
            _ => {
                let msg = "discovered release has no downloadable package asset".to_string();
                self.record_failure(&msg).await;
                return Err(CoreError::Update(msg));
            }
        };

        if asset_name.contains('/') || asset_name.contains('\\') || asset_name.contains("..") {
            let msg = format!("unsafe release asset filename '{asset_name}'");
            self.record_failure(&msg).await;
            return Err(CoreError::Security(msg));
        }

        let user_agent = format!("Dictator/{}", env!("CARGO_PKG_VERSION"));
        let mut download_headers = BTreeMap::new();
        download_headers.insert("User-Agent".to_string(), user_agent.clone());

        let req = EphemeralHttpRequest {
            method: HttpMethod::Get,
            url: asset_url.clone(),
            headers: download_headers,
            body: Vec::new(),
            timeout_ms: RELEASE_DOWNLOAD_TIMEOUT_MS,
            follow_redirects: true,
            verify_remote_ip_within_ms: Some(3_000),
        };

        let mut stream_resp = match self.http_client.send_request_stream(req).await {
            Ok(resp) => resp,
            Err(e) => {
                let msg = format!("failed to start release download: {e}");
                self.record_failure(&msg).await;
                return Err(CoreError::Update(msg));
            }
        };

        if !(200..300).contains(&stream_resp.status) {
            let msg = format!("release asset download HTTP {}", stream_resp.status);
            self.record_failure(&msg).await;
            return Err(CoreError::Update(msg));
        }

        let content_length = stream_resp
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
            .and_then(|(_, v)| v.trim().parse::<u64>().ok())
            .filter(|&n| n > 0);
        let expected_total = content_length.or(info.asset_size).unwrap_or(0);
        self.record_download_progress(0, expected_total).await;

        let mut bytes = Vec::with_capacity(expected_total.min(64 * 1024 * 1024) as usize);
        while let Some(chunk_res) = stream_resp.chunks.recv().await {
            let chunk = match chunk_res {
                Ok(c) => c,
                Err(e) => {
                    let msg = format!("release download stream failed: {e}");
                    self.record_failure(&msg).await;
                    return Err(CoreError::Update(msg));
                }
            };
            bytes.extend_from_slice(&chunk);
            let received = bytes.len() as u64;
            let total = expected_total.max(received);
            self.record_download_progress(received, total).await;
        }

        let expected_sha256 = if let Some(sha) = info
            .expected_sha256
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(sha.to_string())
        } else if let Some(checksum_url) = info
            .checksum_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let mut cs_headers = BTreeMap::new();
            cs_headers.insert("User-Agent".to_string(), user_agent);
            let cs_req = EphemeralHttpRequest {
                method: HttpMethod::Get,
                url: checksum_url.to_string(),
                headers: cs_headers,
                body: Vec::new(),
                timeout_ms: RELEASE_CHECKSUM_TIMEOUT_MS,
                follow_redirects: true,
                verify_remote_ip_within_ms: Some(3_000),
            };
            let cs_resp = match self.http_client.send_request(cs_req).await {
                Ok(resp) => resp,
                Err(e) => {
                    let msg = format!("failed to fetch release checksum manifest: {e}");
                    self.record_failure(&msg).await;
                    return Err(CoreError::Update(msg));
                }
            };
            if !(200..300).contains(&cs_resp.status) {
                let msg = format!("release checksum manifest HTTP {}", cs_resp.status);
                self.record_failure(&msg).await;
                return Err(CoreError::Update(msg));
            }
            let cs_text = match String::from_utf8(cs_resp.body) {
                Ok(s) => s,
                Err(e) => {
                    let msg = format!("release checksum manifest is not valid UTF-8: {e}");
                    self.record_failure(&msg).await;
                    return Err(CoreError::Security(msg));
                }
            };
            match crate::runtime_deps::parse_checksum_file(&cs_text, &asset_name, 64) {
                Ok(hash) => Some(hash),
                Err(e) => {
                    self.record_failure(&e.to_string()).await;
                    return Err(e);
                }
            }
        } else {
            None
        };

        if let Some(expected_hex) = expected_sha256 {
            if let Err(e) = crate::runtime_deps::verify_sha256_hex(&bytes, &expected_hex) {
                self.record_failure(&e.to_string()).await;
                return Err(e);
            }
        }

        tokio::fs::create_dir_all(dest_dir).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ =
                tokio::fs::set_permissions(dest_dir, std::fs::Permissions::from_mode(0o755)).await;
        }

        let final_path = dest_dir.join(&asset_name);
        let tmp_path = dest_dir.join(format!(".{asset_name}.tmp.{}", uuid::Uuid::new_v4()));
        tokio::fs::write(&tmp_path, &bytes).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ =
                tokio::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(0o644)).await;
        }
        if let Err(e) = tokio::fs::rename(&tmp_path, &final_path).await {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err(e.into());
        }

        let item = match self.state.lock().await.clone() {
            AppUpdateState::Available(existing) => existing,
            AppUpdateState::Ready { item, .. } => item,
            _ => AppcastItem {
                version: info.version.clone(),
                build_number: semver_to_build_number(&info.version),
                download_url: asset_url,
                os: std::env::consts::OS.to_string(),
                arch: std::env::consts::ARCH.to_string(),
                dsa_signature: None,
                ed25519_signature: None,
                forbidden: false,
            },
        };

        *self.state.lock().await = AppUpdateState::Ready {
            item,
            archive_path: final_path.clone(),
        };
        *self.last_error.lock().await = None;
        Ok(final_path)
    }

    /// Launches the OS-appropriate installer or opens the GitHub release page.
    pub async fn launch_platform_installer(
        &self,
        package_path: Option<&Path>,
        strategy: UpdateInstallStrategy,
        release_url: &str,
    ) -> CoreResult<UpdateLaunchOutcome> {
        match strategy {
            UpdateInstallStrategy::ManualReleasePage => {
                self.http_client.open_external_https(release_url).await?;
                Ok(UpdateLaunchOutcome::OpenedReleasePage)
            }
            UpdateInstallStrategy::WindowsNsisExe => {
                let path = package_path.ok_or_else(|| {
                    CoreError::Update("missing downloaded Windows NSIS installer path".into())
                })?;
                #[cfg(target_os = "windows")]
                {
                    use std::os::windows::process::CommandExt;

                    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
                    const DETACHED_PROCESS: u32 = 0x0000_0008;

                    std::process::Command::new(path)
                        .creation_flags(CREATE_NEW_PROCESS_GROUP | DETACHED_PROCESS)
                        .spawn()
                        .map_err(|e| {
                            CoreError::Update(format!(
                                "failed to launch Windows NSIS installer '{}': {e}",
                                path.display()
                            ))
                        })?;
                    Ok(UpdateLaunchOutcome::ExitToComplete)
                }
                #[cfg(not(target_os = "windows"))]
                {
                    let _ = path;
                    Err(CoreError::Update(
                        "Windows NSIS installer cannot be launched on this OS".into(),
                    ))
                }
            }
            UpdateInstallStrategy::WindowsMsi => {
                let path = package_path.ok_or_else(|| {
                    CoreError::Update("missing downloaded Windows MSI installer path".into())
                })?;
                #[cfg(target_os = "windows")]
                {
                    launch_windows_msi_elevated_detached(path).await?;
                    Ok(UpdateLaunchOutcome::ExitToComplete)
                }
                #[cfg(not(target_os = "windows"))]
                {
                    let _ = path;
                    Err(CoreError::Update(
                        "Windows MSI installer cannot be launched on this OS".into(),
                    ))
                }
            }
            UpdateInstallStrategy::LinuxAptDeb => {
                let path = package_path.ok_or_else(|| {
                    CoreError::Update("missing downloaded .deb package path".into())
                })?;
                #[cfg(target_os = "linux")]
                {
                    install_linux_package_with_pkexec(path, "apt-get").await?;
                    Ok(UpdateLaunchOutcome::InstalledRestartRecommended)
                }
                #[cfg(not(target_os = "linux"))]
                {
                    let _ = path;
                    Err(CoreError::Update(
                        "Linux apt installer cannot be launched on this OS".into(),
                    ))
                }
            }
            UpdateInstallStrategy::LinuxDnfRpm => {
                let path = package_path.ok_or_else(|| {
                    CoreError::Update("missing downloaded .rpm package path".into())
                })?;
                #[cfg(target_os = "linux")]
                {
                    install_linux_package_with_pkexec(path, "dnf").await?;
                    Ok(UpdateLaunchOutcome::InstalledRestartRecommended)
                }
                #[cfg(not(target_os = "linux"))]
                {
                    let _ = path;
                    Err(CoreError::Update(
                        "Linux dnf installer cannot be launched on this OS".into(),
                    ))
                }
            }
        }
    }
}

#[cfg(target_os = "windows")]
async fn launch_windows_msi_elevated_detached(msi_path: &Path) -> CoreResult<()> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    use crate::runtime_deps::ShellExecuteInfoW;

    const SEE_MASK_NOASYNC: u32 = 0x0000_0100;
    const SW_SHOWNORMAL: i32 = 1;
    const ERROR_CANCELLED: u32 = 1223;

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteExW(p_exec_info: *mut ShellExecuteInfoW) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetLastError() -> u32;
    }

    let raw_path = msi_path.display().to_string();
    let cleaned_path = raw_path.strip_prefix(r"\\?\").unwrap_or(&raw_path);
    let params = format!("/i \"{cleaned_path}\" /passive");

    let verb_wide: Vec<u16> = OsStr::new("runas").encode_wide().chain(Some(0)).collect();
    let file_wide: Vec<u16> = OsStr::new("msiexec.exe")
        .encode_wide()
        .chain(Some(0))
        .collect();
    let params_wide: Vec<u16> = OsStr::new(&params).encode_wide().chain(Some(0)).collect();

    tokio::task::spawn_blocking(move || -> CoreResult<()> {
        let mut sei = ShellExecuteInfoW {
            cb_size: core::mem::size_of::<ShellExecuteInfoW>() as u32,
            f_mask: SEE_MASK_NOASYNC,
            hwnd: core::ptr::null_mut(),
            lp_verb: verb_wide.as_ptr(),
            lp_file: file_wide.as_ptr(),
            lp_parameters: params_wide.as_ptr(),
            lp_directory: core::ptr::null(),
            n_show: SW_SHOWNORMAL,
            h_inst_app: core::ptr::null_mut(),
            lp_id_list: core::ptr::null_mut(),
            lp_class: core::ptr::null(),
            hkey_class: core::ptr::null_mut(),
            dw_hot_key: 0,
            h_icon_or_monitor: core::ptr::null_mut(),
            h_process: core::ptr::null_mut(),
        };

        let ok = unsafe { ShellExecuteExW(&mut sei) };
        if ok == 0 {
            let err_code = unsafe { GetLastError() };
            if err_code == ERROR_CANCELLED {
                return Err(CoreError::Update(
                    "Windows UAC prompt was cancelled while launching MSI update installer".into(),
                ));
            }
            return Err(CoreError::Update(format!(
                "ShellExecuteExW(runas) failed to launch msiexec.exe (Win32 error {err_code})"
            )));
        }
        Ok(())
    })
    .await
    .map_err(|e| CoreError::Update(format!("Windows MSI launcher task failed: {e}")))?
}

#[cfg(target_os = "linux")]
async fn install_linux_package_with_pkexec(package_path: &Path, pkg_mgr: &str) -> CoreResult<()> {
    use std::os::unix::fs::PermissionsExt;

    let abs_source = if package_path.is_absolute() {
        package_path.to_path_buf()
    } else {
        std::env::current_dir()?.join(package_path)
    };

    let has_display = std::env::var_os("DISPLAY").is_some()
        || std::env::var_os("WAYLAND_DISPLAY").is_some();
    let pkexec_bin = crate::runtime_deps::find_in_path("pkexec");
    if !has_display || pkexec_bin.is_none() {
        return Err(CoreError::Update(format!(
            "Interactive polkit elevation (pkexec + graphical session) is unavailable. Install manually with: sudo {pkg_mgr} install -y \"{}\"",
            abs_source.display()
        )));
    }
    let pkexec = pkexec_bin.expect("checked above");

    // Stage into a world-traversable 0o755 temp directory with 0o644 file permissions so
    // unprivileged package manager helpers (e.g. `_apt`) can always read the package even
    // when `$HOME` is 0o700.
    let staging_dir = std::env::temp_dir().join("dictator-update");
    tokio::fs::create_dir_all(&staging_dir).await?;
    let _ = tokio::fs::set_permissions(&staging_dir, std::fs::Permissions::from_mode(0o755)).await;

    let file_name = abs_source
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| CoreError::Update("invalid update package filename".into()))?;
    let staged_path = staging_dir.join(file_name);
    if staged_path != abs_source {
        tokio::fs::copy(&abs_source, &staged_path).await?;
    }
    let _ = tokio::fs::set_permissions(&staged_path, std::fs::Permissions::from_mode(0o644)).await;

    let output = tokio::process::Command::new(pkexec)
        .arg(pkg_mgr)
        .args(["install", "-y"])
        .arg(&staged_path)
        .output()
        .await
        .map_err(|e| CoreError::Update(format!("failed to invoke pkexec {pkg_mgr}: {e}")))?;

    if staged_path != abs_source {
        let _ = tokio::fs::remove_file(&staged_path).await;
    }

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(CoreError::Update(if stderr.is_empty() {
            format!("pkexec {pkg_mgr} install failed with status {}", output.status)
        } else {
            format!(
                "pkexec {pkg_mgr} install failed ({}): {stderr}",
                output.status
            )
        }));
    }

    Ok(())
}

/// Pure-Rust SemVer 2.0.0 comparator: returns `true` when `candidate` is strictly newer than `current`.
/// Strips optional leading `v`/`V`, ignores `+build` metadata, and treats release > prerelease.
#[must_use]
pub fn is_newer_semver(current: &str, candidate: &str) -> bool {
    let Some(cur) = parse_semver(current) else {
        return false;
    };
    let Some(cand) = parse_semver(candidate) else {
        return false;
    };
    cand > cur
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedSemver {
    major: u64,
    minor: u64,
    patch: u64,
    prerelease: Vec<String>,
}

impl Ord for ParsedSemver {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        let core = (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch));
        if core != std::cmp::Ordering::Equal {
            return core;
        }
        match (self.prerelease.is_empty(), other.prerelease.is_empty()) {
            (true, true) => std::cmp::Ordering::Equal,
            (true, false) => std::cmp::Ordering::Greater,
            (false, true) => std::cmp::Ordering::Less,
            (false, false) => {
                for (a, b) in self.prerelease.iter().zip(other.prerelease.iter()) {
                    let a_num = a.parse::<u64>().ok();
                    let b_num = b.parse::<u64>().ok();
                    let ord = match (a_num, b_num) {
                        (Some(an), Some(bn)) => an.cmp(&bn),
                        (Some(_), None) => std::cmp::Ordering::Less,
                        (None, Some(_)) => std::cmp::Ordering::Greater,
                        (None, None) => a.cmp(b),
                    };
                    if ord != std::cmp::Ordering::Equal {
                        return ord;
                    }
                }
                self.prerelease.len().cmp(&other.prerelease.len())
            }
        }
    }
}

impl PartialOrd for ParsedSemver {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

fn parse_semver(raw: &str) -> Option<ParsedSemver> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    if trimmed.is_empty() {
        return None;
    }
    let without_build = trimmed.split('+').next().unwrap_or(trimmed);
    let (core, pre_opt) = match without_build.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (without_build, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = match parts.next() {
        Some(p) => p.parse::<u64>().ok()?,
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }
    let prerelease = match pre_opt {
        Some(pre) if !pre.is_empty() => pre.split('.').map(ToString::to_string).collect(),
        Some(_) => return None,
        None => Vec::new(),
    };
    Some(ParsedSemver {
        major,
        minor,
        patch,
        prerelease,
    })
}

fn semver_to_build_number(version: &str) -> u64 {
    parse_semver(version)
        .map(|v| {
            v.major
                .saturating_mul(1_000_000)
                .saturating_add(v.minor.saturating_mul(1_000))
                .saturating_add(v.patch)
        })
        .unwrap_or(0)
}

/// Detects the native update install strategy for the current host OS and package manager.
#[must_use]
pub fn detect_install_strategy() -> UpdateInstallStrategy {
    #[cfg(target_os = "linux")]
    {
        let os_release = std::fs::read_to_string("/etc/os-release").ok();
        let has_dpkg_apt = crate::runtime_deps::find_in_path("dpkg").is_some()
            && crate::runtime_deps::find_in_path("apt-get").is_some();
        let has_rpm_dnf = crate::runtime_deps::find_in_path("rpm").is_some()
            && crate::runtime_deps::find_in_path("dnf").is_some();
        detect_install_strategy_from(
            std::env::consts::OS,
            std::env::consts::ARCH,
            os_release.as_deref(),
            has_dpkg_apt,
            has_rpm_dnf,
        )
    }
    #[cfg(not(target_os = "linux"))]
    {
        detect_install_strategy_from(
            std::env::consts::OS,
            std::env::consts::ARCH,
            None,
            false,
            false,
        )
    }
}

/// Pure, testable OS & Linux package-manager strategy detector.
#[must_use]
pub fn detect_install_strategy_from(
    os: &str,
    arch: &str,
    os_release: Option<&str>,
    has_dpkg_apt: bool,
    has_rpm_dnf: bool,
) -> UpdateInstallStrategy {
    let is_x86_64 = arch.eq_ignore_ascii_case("x86_64") || arch.eq_ignore_ascii_case("amd64");
    if !is_x86_64 {
        return UpdateInstallStrategy::ManualReleasePage;
    }

    if os.eq_ignore_ascii_case("windows") {
        return UpdateInstallStrategy::WindowsNsisExe;
    }

    if os.eq_ignore_ascii_case("linux") {
        let mut tokens: Vec<String> = Vec::new();
        if let Some(content) = os_release {
            if let Some(id) = parse_os_release_field(content, "ID") {
                tokens.push(id.to_ascii_lowercase());
            }
            if let Some(id_like) = parse_os_release_field(content, "ID_LIKE") {
                for tok in id_like.split_whitespace() {
                    tokens.push(tok.to_ascii_lowercase());
                }
            }
        }

        let is_deb_distro = tokens
            .iter()
            .any(|t| matches!(t.as_str(), "debian" | "ubuntu"));
        let is_rpm_distro = tokens.iter().any(|t| {
            matches!(
                t.as_str(),
                "fedora"
                    | "rhel"
                    | "centos"
                    | "rocky"
                    | "almalinux"
                    | "nobara"
                    | "suse"
                    | "opensuse"
                    | "opensuse-tumbleweed"
                    | "opensuse-leap"
            )
        });
        let is_arch_distro = tokens.iter().any(|t| {
            matches!(
                t.as_str(),
                "arch" | "archlinux" | "manjaro" | "endeavouros" | "cachyos" | "garuda" | "omarchy"
            )
        });

        if is_deb_distro {
            return UpdateInstallStrategy::LinuxAptDeb;
        }
        if is_rpm_distro {
            return UpdateInstallStrategy::LinuxDnfRpm;
        }
        if is_arch_distro {
            return UpdateInstallStrategy::ManualReleasePage;
        }
        if has_dpkg_apt {
            return UpdateInstallStrategy::LinuxAptDeb;
        }
        if has_rpm_dnf {
            return UpdateInstallStrategy::LinuxDnfRpm;
        }
        return UpdateInstallStrategy::ManualReleasePage;
    }

    UpdateInstallStrategy::ManualReleasePage
}

/// Returns a concise human-readable label for the current host OS and package manager.
#[must_use]
pub fn detect_host_os_label() -> String {
    let arch = std::env::consts::ARCH;
    if cfg!(target_os = "windows") {
        return format!("Windows {arch}");
    }
    if cfg!(target_os = "linux") {
        let os_release = std::fs::read_to_string("/etc/os-release").ok();
        let pretty = os_release
            .as_deref()
            .and_then(|c| parse_os_release_field(c, "PRETTY_NAME"))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Linux".to_string());
        return match detect_install_strategy() {
            UpdateInstallStrategy::LinuxAptDeb => format!("{pretty} (apt)"),
            UpdateInstallStrategy::LinuxDnfRpm => format!("{pretty} (dnf)"),
            _ => {
                if pretty.contains(arch) {
                    pretty
                } else {
                    format!("{pretty} {arch}")
                }
            }
        };
    }
    format!("{} {arch}", std::env::consts::OS)
}

fn parse_os_release_field(content: &str, key: &str) -> Option<String> {
    let prefix = format!("{key}=");
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(val) = line.strip_prefix(&prefix) {
            let unquoted = val
                .trim()
                .trim_matches('"')
                .trim_matches('\'')
                .trim()
                .to_string();
            return Some(unquoted);
        }
    }
    None
}

/// Selects the best matching release package asset and companion SHA-256 checksum for `(os, arch, preferred)`.
#[must_use]
pub fn select_release_asset(
    release: &GitHubRelease,
    os: &str,
    arch: &str,
    preferred: UpdateInstallStrategy,
) -> DiscoveredReleaseUpdate {
    let version = release
        .tag_name
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_string();
    let release_notes = release.body.clone().unwrap_or_default();
    let release_url = if release.html_url.trim().is_empty() {
        DEFAULT_GITHUB_RELEASES_PAGE_URL.to_string()
    } else {
        release.html_url.clone()
    };

    let is_x86_64 = arch.eq_ignore_ascii_case("x86_64") || arch.eq_ignore_ascii_case("amd64");

    let mut chosen: Option<(&GitHubReleaseAsset, UpdateInstallStrategy)> = None;

    if is_x86_64 {
        match preferred {
            UpdateInstallStrategy::WindowsNsisExe if os.eq_ignore_ascii_case("windows") => {
                chosen = pick_windows_exe(&release.assets)
                    .map(|a| (a, UpdateInstallStrategy::WindowsNsisExe))
                    .or_else(|| {
                        pick_windows_msi(&release.assets)
                            .map(|a| (a, UpdateInstallStrategy::WindowsMsi))
                    });
            }
            UpdateInstallStrategy::WindowsMsi if os.eq_ignore_ascii_case("windows") => {
                chosen = pick_windows_msi(&release.assets)
                    .map(|a| (a, UpdateInstallStrategy::WindowsMsi))
                    .or_else(|| {
                        pick_windows_exe(&release.assets)
                            .map(|a| (a, UpdateInstallStrategy::WindowsNsisExe))
                    });
            }
            UpdateInstallStrategy::LinuxAptDeb if os.eq_ignore_ascii_case("linux") => {
                chosen = pick_linux_pkg(&release.assets, ".deb")
                    .map(|a| (a, UpdateInstallStrategy::LinuxAptDeb));
            }
            UpdateInstallStrategy::LinuxDnfRpm if os.eq_ignore_ascii_case("linux") => {
                chosen = pick_linux_pkg(&release.assets, ".rpm")
                    .map(|a| (a, UpdateInstallStrategy::LinuxDnfRpm));
            }
            _ => {}
        }
    }

    if let Some((asset, strategy)) = chosen {
        let expected_sha256 = asset.digest.as_deref().and_then(parse_sha256_digest_field);
        let checksum_url = find_companion_checksum_url(&release.assets, &asset.name);
        DiscoveredReleaseUpdate {
            version,
            tag_name: release.tag_name.clone(),
            release_notes,
            release_url,
            asset_name: Some(asset.name.clone()),
            asset_url: Some(asset.browser_download_url.clone()),
            asset_size: (asset.size > 0).then_some(asset.size),
            checksum_url,
            expected_sha256,
            strategy,
        }
    } else {
        DiscoveredReleaseUpdate {
            version,
            tag_name: release.tag_name.clone(),
            release_notes,
            release_url,
            asset_name: None,
            asset_url: None,
            asset_size: None,
            checksum_url: None,
            expected_sha256: None,
            strategy: UpdateInstallStrategy::ManualReleasePage,
        }
    }
}

fn is_auxiliary_file(name_lower: &str) -> bool {
    name_lower.ends_with(".sha256")
        || name_lower.ends_with(".sha512")
        || name_lower.ends_with(".sig")
        || name_lower.ends_with(".asc")
        || name_lower == "sha256sums"
        || name_lower == "sha256sums.txt"
}

fn is_arm_arch_name(name_lower: &str) -> bool {
    name_lower.contains("arm64") || name_lower.contains("aarch64")
}

fn is_x64_arch_name(name_lower: &str) -> bool {
    name_lower.contains("x86_64") || name_lower.contains("amd64") || name_lower.contains("x64")
}

fn pick_windows_exe(assets: &[GitHubReleaseAsset]) -> Option<&GitHubReleaseAsset> {
    let candidates: Vec<&GitHubReleaseAsset> = assets
        .iter()
        .filter(|a| {
            let lower = a.name.to_ascii_lowercase();
            lower.ends_with(".exe") && !is_auxiliary_file(&lower) && !is_arm_arch_name(&lower)
        })
        .collect();
    candidates
        .iter()
        .copied()
        .find(|a| a.name.to_ascii_lowercase().ends_with("-setup.exe"))
        .or_else(|| candidates.first().copied())
}

fn pick_windows_msi(assets: &[GitHubReleaseAsset]) -> Option<&GitHubReleaseAsset> {
    assets.iter().find(|a| {
        let lower = a.name.to_ascii_lowercase();
        lower.ends_with(".msi") && !is_auxiliary_file(&lower) && !is_arm_arch_name(&lower)
    })
}

fn pick_linux_pkg<'a>(
    assets: &'a [GitHubReleaseAsset],
    ext: &str,
) -> Option<&'a GitHubReleaseAsset> {
    let candidates: Vec<&GitHubReleaseAsset> = assets
        .iter()
        .filter(|a| {
            let lower = a.name.to_ascii_lowercase();
            lower.ends_with(ext)
                && !is_auxiliary_file(&lower)
                && !is_arm_arch_name(&lower)
                && !lower.contains("i386")
                && !lower.contains("i686")
        })
        .collect();
    candidates
        .iter()
        .copied()
        .find(|a| is_x64_arch_name(&a.name.to_ascii_lowercase()))
        .or_else(|| candidates.first().copied())
}

fn parse_sha256_digest_field(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let hex_part = trimmed
        .strip_prefix("sha256:")
        .or_else(|| trimmed.strip_prefix("SHA256:"))?
        .trim()
        .to_ascii_lowercase();
    if hex_part.len() == 64 && hex_part.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(hex_part)
    } else {
        None
    }
}

fn find_companion_checksum_url(
    assets: &[GitHubReleaseAsset],
    asset_name: &str,
) -> Option<String> {
    let exact_name = format!("{asset_name}.sha256");
    if let Some(exact) = assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(&exact_name))
    {
        return Some(exact.browser_download_url.clone());
    }
    assets
        .iter()
        .find(|a| {
            a.name.eq_ignore_ascii_case("SHA256SUMS")
                || a.name.eq_ignore_ascii_case("SHA256SUMS.txt")
        })
        .map(|a| a.browser_download_url.clone())
}

/// Parses appcast XML `<item>` entries and filters by forbidden, build > current, OS/arch, and Ed25519 signature.
#[must_use]
pub fn parse_appcast_xml(
    xml: &str,
    current_build: u64,
    target_os: &str,
    target_arch: &str,
    require_ed25519: bool,
) -> Vec<AppcastItem> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<item>") {
        let after_start = &rest[start + 6..];
        let Some(end) = after_start.find("</item>") else {
            break;
        };
        let block = &after_start[..end];
        rest = &after_start[end + 7..];

        let version = extract_xml_tag(block, "version").unwrap_or_default();
        let build_number = extract_xml_tag(block, "build")
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        let download_url = extract_xml_tag(block, "url").unwrap_or_default();
        let os = extract_xml_tag(block, "os").unwrap_or_else(|| target_os.to_string());
        let arch = extract_xml_tag(block, "arch").unwrap_or_else(|| target_arch.to_string());
        let dsa_signature = extract_xml_tag(block, "dsaSignature");
        let ed25519_signature = extract_xml_tag(block, "ed25519Signature");
        let forbidden = extract_xml_tag(block, "forbidden")
            .is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1");

        if forbidden || build_number <= current_build {
            continue;
        }
        if !os.eq_ignore_ascii_case(target_os) || !arch.eq_ignore_ascii_case(target_arch) {
            continue;
        }
        if require_ed25519 && ed25519_signature.as_deref().is_none_or(str::is_empty) {
            continue;
        }

        out.push(AppcastItem {
            version,
            build_number,
            download_url,
            os,
            arch,
            dsa_signature,
            ed25519_signature,
            forbidden,
        });
    }
    out
}

fn extract_xml_tag(block: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = block.find(&open)? + open.len();
    let end = block[start..].find(&close)? + start;
    Some(block[start..end].trim().to_string())
}

#[cfg(test)]
mod tests {
    use dictator_liberated_platform_common::{
        EphemeralHttpResponse, MockPlatformBundle, PlatformServices,
    };
    use sha2::{Digest, Sha256};
    use tempfile::tempdir;

    use super::*;

    fn make_manager(bundle: &MockPlatformBundle) -> AppUpdateManager {
        AppUpdateManager::new(
            bundle.http_client(),
            bundle.package_verifier(),
            bundle.relocation(),
            Vec::new(),
            Vec::new(),
        )
    }

    #[test]
    fn semver_comparison_handles_prefixes_core_and_prerelease() {
        assert!(is_newer_semver("0.1.0", "v0.1.1"));
        assert!(is_newer_semver("v0.1.0", "V0.2.0"));
        assert!(is_newer_semver("0.9.9", "1.0.0"));
        assert!(is_newer_semver("1.0.0-rc.1", "1.0.0"));
        assert!(is_newer_semver("1.0.0-alpha.1", "1.0.0-alpha.2"));
        assert!(is_newer_semver("1.0.0-alpha.2", "1.0.0-beta.1"));

        assert!(!is_newer_semver("1.0.0", "1.0.0"));
        assert!(!is_newer_semver("1.0.0", "v1.0.0"));
        assert!(!is_newer_semver("1.0.0", "1.0.0-rc.1"));
        assert!(!is_newer_semver("0.2.0", "0.1.9"));
        assert!(!is_newer_semver("0.1.0", "not-a-version"));
    }

    #[test]
    fn detect_install_strategy_from_covers_windows_deb_rpm_arch_and_fallbacks() {
        assert_eq!(
            detect_install_strategy_from("windows", "x86_64", None, false, false),
            UpdateInstallStrategy::WindowsNsisExe
        );
        assert_eq!(
            detect_install_strategy_from("windows", "aarch64", None, false, false),
            UpdateInstallStrategy::ManualReleasePage
        );

        let ubuntu = "ID=ubuntu\nID_LIKE=debian\nPRETTY_NAME=\"Ubuntu 24.04.1 LTS\"\n";
        assert_eq!(
            detect_install_strategy_from("linux", "x86_64", Some(ubuntu), true, false),
            UpdateInstallStrategy::LinuxAptDeb
        );

        let fedora = "ID=fedora\nPRETTY_NAME=\"Fedora Linux 41\"\n";
        assert_eq!(
            detect_install_strategy_from("linux", "x86_64", Some(fedora), false, true),
            UpdateInstallStrategy::LinuxDnfRpm
        );

        let rhel_like = "ID=rocky\nID_LIKE=\"rhel centos fedora\"\n";
        assert_eq!(
            detect_install_strategy_from("linux", "x86_64", Some(rhel_like), false, true),
            UpdateInstallStrategy::LinuxDnfRpm
        );

        let arch = "ID=arch\nPRETTY_NAME=\"Arch Linux\"\n";
        assert_eq!(
            detect_install_strategy_from("linux", "x86_64", Some(arch), false, false),
            UpdateInstallStrategy::ManualReleasePage
        );

        // Fallback to PATH binaries when os-release is missing
        assert_eq!(
            detect_install_strategy_from("linux", "x86_64", None, true, false),
            UpdateInstallStrategy::LinuxAptDeb
        );
        assert_eq!(
            detect_install_strategy_from("linux", "x86_64", None, false, true),
            UpdateInstallStrategy::LinuxDnfRpm
        );
        assert_eq!(
            detect_install_strategy_from("macos", "x86_64", None, false, false),
            UpdateInstallStrategy::ManualReleasePage
        );
    }

    #[test]
    fn select_release_asset_matches_windows_exe_msi_deb_rpm_and_checksums() {
        let digest = "a".repeat(64);
        let release = GitHubRelease {
            tag_name: "v0.2.0".into(),
            name: Some("Dictator 0.2.0".into()),
            body: Some("Release notes".into()),
            html_url: "https://github.com/Normahub/dictator-liberated/releases/tag/v0.2.0".into(),
            draft: false,
            prerelease: false,
            assets: vec![
                GitHubReleaseAsset {
                    name: "Dictator_0.2.0_arm64-setup.exe".into(),
                    browser_download_url: "https://example.invalid/arm64-setup.exe".into(),
                    size: 100,
                    content_type: None,
                    digest: None,
                },
                GitHubReleaseAsset {
                    name: "Dictator_0.2.0_x64-setup.exe".into(),
                    browser_download_url: "https://example.invalid/x64-setup.exe".into(),
                    size: 200,
                    content_type: None,
                    digest: Some(format!("sha256:{digest}")),
                },
                GitHubReleaseAsset {
                    name: "Dictator_0.2.0_x64-setup.exe.sha256".into(),
                    browser_download_url: "https://example.invalid/x64-setup.exe.sha256".into(),
                    size: 64,
                    content_type: None,
                    digest: None,
                },
                GitHubReleaseAsset {
                    name: "Dictator_0.2.0_x64_en-US.msi".into(),
                    browser_download_url: "https://example.invalid/x64.msi".into(),
                    size: 210,
                    content_type: None,
                    digest: None,
                },
                GitHubReleaseAsset {
                    name: "dictator_0.2.0_amd64.deb".into(),
                    browser_download_url: "https://example.invalid/dictator_amd64.deb".into(),
                    size: 300,
                    content_type: None,
                    digest: None,
                },
                GitHubReleaseAsset {
                    name: "dictator-0.2.0-1.x86_64.rpm".into(),
                    browser_download_url: "https://example.invalid/dictator.x86_64.rpm".into(),
                    size: 310,
                    content_type: None,
                    digest: None,
                },
                GitHubReleaseAsset {
                    name: "SHA256SUMS.txt".into(),
                    browser_download_url: "https://example.invalid/SHA256SUMS.txt".into(),
                    size: 256,
                    content_type: None,
                    digest: None,
                },
            ],
        };

        let win = select_release_asset(
            &release,
            "windows",
            "x86_64",
            UpdateInstallStrategy::WindowsNsisExe,
        );
        assert_eq!(win.strategy, UpdateInstallStrategy::WindowsNsisExe);
        assert_eq!(win.asset_name.as_deref(), Some("Dictator_0.2.0_x64-setup.exe"));
        assert_eq!(
            win.checksum_url.as_deref(),
            Some("https://example.invalid/x64-setup.exe.sha256")
        );
        assert_eq!(win.expected_sha256.as_deref(), Some(digest.as_str()));

        let deb = select_release_asset(
            &release,
            "linux",
            "x86_64",
            UpdateInstallStrategy::LinuxAptDeb,
        );
        assert_eq!(deb.strategy, UpdateInstallStrategy::LinuxAptDeb);
        assert_eq!(deb.asset_name.as_deref(), Some("dictator_0.2.0_amd64.deb"));
        assert_eq!(
            deb.checksum_url.as_deref(),
            Some("https://example.invalid/SHA256SUMS.txt")
        );

        let rpm = select_release_asset(
            &release,
            "linux",
            "x86_64",
            UpdateInstallStrategy::LinuxDnfRpm,
        );
        assert_eq!(rpm.strategy, UpdateInstallStrategy::LinuxDnfRpm);
        assert_eq!(
            rpm.asset_name.as_deref(),
            Some("dictator-0.2.0-1.x86_64.rpm")
        );
    }

    #[test]
    fn select_release_asset_falls_back_to_msi_and_manual_release_page() {
        let msi_only = GitHubRelease {
            tag_name: "v0.3.0".into(),
            name: None,
            body: None,
            html_url: "https://github.com/Normahub/dictator-liberated/releases/tag/v0.3.0".into(),
            draft: false,
            prerelease: false,
            assets: vec![GitHubReleaseAsset {
                name: "Dictator_0.3.0_x64.msi".into(),
                browser_download_url: "https://example.invalid/Dictator.msi".into(),
                size: 123,
                content_type: None,
                digest: None,
            }],
        };

        let win = select_release_asset(
            &msi_only,
            "windows",
            "x86_64",
            UpdateInstallStrategy::WindowsNsisExe,
        );
        assert_eq!(win.strategy, UpdateInstallStrategy::WindowsMsi);
        assert_eq!(win.asset_name.as_deref(), Some("Dictator_0.3.0_x64.msi"));

        let deb_missing = select_release_asset(
            &msi_only,
            "linux",
            "x86_64",
            UpdateInstallStrategy::LinuxAptDeb,
        );
        assert_eq!(deb_missing.strategy, UpdateInstallStrategy::ManualReleasePage);
        assert!(deb_missing.asset_url.is_none());
    }

    #[tokio::test]
    async fn check_github_release_download_verify_and_sha256_mismatch() {
        let bundle = MockPlatformBundle::new();
        let mgr = make_manager(&bundle);
        let payload = b"fake-nsis-installer-payload".to_vec();
        let good_sha = hex::encode(Sha256::digest(&payload));

        let release_json = serde_json::json!({
            "tag_name": "v0.4.0",
            "body": "Big update",
            "html_url": "https://github.com/Normahub/dictator-liberated/releases/tag/v0.4.0",
            "draft": false,
            "prerelease": false,
            "assets": [
                {
                    "name": "Dictator_0.4.0_x64-setup.exe",
                    "browser_download_url": "https://objects.githubusercontent.com/dictator-setup.exe",
                    "size": payload.len()
                },
                {
                    "name": "Dictator_0.4.0_x64-setup.exe.sha256",
                    "browser_download_url": "https://objects.githubusercontent.com/dictator-setup.exe.sha256",
                    "size": 90
                }
            ]
        });

        {
            let mut q = bundle.network_http.canned_responses.lock().unwrap();
            q.push_back(EphemeralHttpResponse {
                status: 200,
                headers: BTreeMap::new(),
                body: serde_json::to_vec(&release_json).unwrap(),
                resolved_remote_ip: None,
            });
            q.push_back(EphemeralHttpResponse {
                status: 200,
                headers: BTreeMap::new(),
                body: payload.clone(),
                resolved_remote_ip: None,
            });
            q.push_back(EphemeralHttpResponse {
                status: 200,
                headers: BTreeMap::new(),
                body: format!("{good_sha}  Dictator_0.4.0_x64-setup.exe\n").into_bytes(),
                resolved_remote_ip: None,
            });
        }

        let found = mgr
            .check_github_release("0.1.0", DEFAULT_GITHUB_RELEASES_API_URL, "windows", "x86_64")
            .await
            .unwrap()
            .expect("should discover newer release");
        assert_eq!(found.version, "0.4.0");
        assert_eq!(found.strategy, UpdateInstallStrategy::WindowsNsisExe);

        let dir = tempdir().unwrap();
        let staged = mgr.download_and_verify_release(dir.path()).await.unwrap();
        assert_eq!(staged, dir.path().join("Dictator_0.4.0_x64-setup.exe"));
        assert_eq!(std::fs::read(&staged).unwrap(), payload);
        assert_eq!(mgr.download_progress_percent().await, Some(100));
        assert!(matches!(mgr.state().await, AppUpdateState::Ready { .. }));

        // Verify CDN download request did NOT send Accept: application/vnd.github+json
        {
            let reqs = bundle.network_http.recorded_requests.lock().unwrap();
            assert_eq!(reqs.len(), 3);
            assert_eq!(
                reqs[0].headers.get("Accept").map(String::as_str),
                Some("application/vnd.github+json")
            );
            assert!(!reqs[1].headers.contains_key("Accept"));
            assert!(reqs[1].headers.contains_key("User-Agent"));
            assert!(!reqs[2].headers.contains_key("Accept"));
        }

        // Now test SHA-256 mismatch rejection
        {
            let mut q = bundle.network_http.canned_responses.lock().unwrap();
            q.push_back(EphemeralHttpResponse {
                status: 200,
                headers: BTreeMap::new(),
                body: b"tampered-bytes".to_vec(),
                resolved_remote_ip: None,
            });
            q.push_back(EphemeralHttpResponse {
                status: 200,
                headers: BTreeMap::new(),
                body: format!("{good_sha}  Dictator_0.4.0_x64-setup.exe\n").into_bytes(),
                resolved_remote_ip: None,
            });
        }
        let err = mgr
            .download_and_verify_release(dir.path())
            .await
            .expect_err("tampered download must fail with CoreError::Security");
        assert!(matches!(err, CoreError::Security(_)));
        assert!(mgr.last_error().await.is_some());

        // Test ManualReleasePage launch
        let outcome = mgr
            .launch_platform_installer(
                None,
                UpdateInstallStrategy::ManualReleasePage,
                &found.release_url,
            )
            .await
            .unwrap();
        assert_eq!(outcome, UpdateLaunchOutcome::OpenedReleasePage);
        assert_eq!(
            bundle.network_http.opened_urls.lock().unwrap().as_slice(),
            &[found.release_url]
        );
    }
}
