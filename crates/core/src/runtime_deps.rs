//! Automatic downloading, strict checksum verification, and private-runtime resolution
//! for host VM & MCP runtime dependencies (`qemu`, `OVMF`, `node`, `uv`, `zstd`) from official mirrors.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dictator_liberated_platform_common::{
    ArchiveAndIsoTooling, AtomicFs, EphemeralHttpClient, EphemeralHttpRequest, FsVolumeInspector,
    HttpMethod, PrivateRuntimePaths,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256, Sha512};
use subtle::ConstantTimeEq;
use url::Url;

use crate::config::StorageRoots;
use crate::error::{CoreError, CoreResult};
use crate::sources_manifest::{load_embedded_sources_manifest, SourcesManifest};
use crate::ssrf::SsrfGuard;

const DOWNLOAD_TIMEOUT_MS: u64 = 120_000;
const CHECKSUM_TIMEOUT_MS: u64 = 30_000;
const MIN_HOST_FREE_FOR_RUNTIME_BYTES: u64 = 1024 * 1024 * 1024; // 1 GiB

/// Snapshot of host VM & MCP runtime dependency availability.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostDependencyReport {
    pub runtimes_dir: PathBuf,
    pub qemu_system: Option<PathBuf>,
    pub qemu_img: Option<PathBuf>,
    pub ovmf_code: Option<PathBuf>,
    pub ovmf_vars: Option<PathBuf>,
    pub accel_mode: String,
    pub hw_accel_available: bool,
    pub node_bin: Option<PathBuf>,
    pub uv_bin: Option<PathBuf>,
    pub zstd_bin: Option<PathBuf>,
    pub vm_ready: bool,
    pub missing_vm_components: Vec<String>,
}

/// Resolved QEMU/OVMF runtime ready for VM provisioning and execution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedVmRuntime {
    pub qemu_system: PathBuf,
    pub qemu_img: Option<PathBuf>,
    pub ovmf_code: Option<PathBuf>,
    pub ovmf_vars: Option<PathBuf>,
    pub accel_mode: String,
    pub from_private_runtime: bool,
}

/// Validates that a runtime download URL passes SSRF Stage-1 checks AND strictly uses `https://`.
pub fn validate_official_https_url(
    raw_url: &str,
    host_interface_ips: &[IpAddr],
) -> CoreResult<Url> {
    let parsed = SsrfGuard::validate_url_stage1(raw_url, host_interface_ips)?;
    if parsed.scheme() != "https" {
        return Err(CoreError::Security(format!(
            "runtime dependency mirror must use HTTPS, got '{}'",
            parsed.scheme()
        )));
    }
    Ok(parsed)
}

/// Parses a standard checksum manifest (`SHASUMS256.txt`, `.sha256`, `.sha512`) and returns
/// the lowercase hex digest matching `expected_filename` with exact `expected_hex_len`.
pub fn parse_checksum_file(
    body: &str,
    expected_filename: &str,
    expected_hex_len: usize,
) -> CoreResult<String> {
    let target_name = expected_filename.trim();
    let mut single_hash_fallback: Option<String> = None;
    let mut non_empty_lines = 0usize;

    for raw_line in body.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        non_empty_lines += 1;

        let mut parts = line.split_whitespace();
        let Some(first) = parts.next() else {
            continue;
        };
        let hash_candidate = first.trim().to_ascii_lowercase();
        let is_valid_hex = hash_candidate.len() == expected_hex_len
            && hash_candidate.bytes().all(|b| b.is_ascii_hexdigit());
        if !is_valid_hex {
            continue;
        }

        if let Some(file_token) = parts.next() {
            let cleaned = file_token
                .trim_start_matches('*')
                .trim_start_matches("./")
                .trim();
            if cleaned == target_name
                || cleaned.ends_with(&format!("/{target_name}"))
                || cleaned.ends_with(&format!("\\{target_name}"))
            {
                return Ok(hash_candidate);
            }
        } else if non_empty_lines == 1 {
            single_hash_fallback = Some(hash_candidate);
        }
    }

    if non_empty_lines == 1 {
        if let Some(hash) = single_hash_fallback {
            return Ok(hash);
        }
    }

    Err(CoreError::Security(format!(
        "checksum entry for '{target_name}' (hex len {expected_hex_len}) not found in checksum manifest"
    )))
}

/// Strictly verifies `bytes` against an expected 64-char SHA-256 hex digest.
/// Refuses tampered payloads with `CoreError::Security`.
pub fn verify_sha256_hex(bytes: &[u8], expected_hex: &str) -> CoreResult<()> {
    let expected = expected_hex.trim().to_ascii_lowercase();
    if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(CoreError::Security(format!(
            "invalid expected SHA-256 digest length/format: '{expected_hex}'"
        )));
    }
    let actual = hex::encode(Sha256::digest(bytes));
    if bool::from(actual.as_bytes().ct_eq(expected.as_bytes())) {
        Ok(())
    } else {
        Err(CoreError::Security(format!(
            "SHA-256 checksum mismatch (possible tampered download): expected {expected}, got {actual}"
        )))
    }
}

/// Strictly verifies `bytes` against an expected 128-char SHA-512 hex digest.
/// Refuses tampered payloads with `CoreError::Security`.
pub fn verify_sha512_hex(bytes: &[u8], expected_hex: &str) -> CoreResult<()> {
    let expected = expected_hex.trim().to_ascii_lowercase();
    if expected.len() != 128 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(CoreError::Security(format!(
            "invalid expected SHA-512 digest length/format: '{expected_hex}'"
        )));
    }
    let actual = hex::encode(Sha512::digest(bytes));
    if bool::from(actual.as_bytes().ct_eq(expected.as_bytes())) {
        Ok(())
    } else {
        Err(CoreError::Security(format!(
            "SHA-512 checksum mismatch (possible tampered download): expected {expected}, got {actual}"
        )))
    }
}

/// Manages host VM & MCP runtime dependency probing, official mirror downloads,
/// strict SHA-256/SHA-512 verification, and private `runtimes_dir()` installation.
pub struct RuntimeDepsManager {
    http_client: Arc<dyn EphemeralHttpClient>,
    archive_iso: Arc<dyn ArchiveAndIsoTooling>,
    atomic_fs: Arc<dyn AtomicFs>,
    fs_inspector: Option<Arc<dyn FsVolumeInspector>>,
    host_interface_ips: Vec<IpAddr>,
    manifest: SourcesManifest,
}

impl RuntimeDepsManager {
    #[must_use]
    pub fn new(
        http_client: Arc<dyn EphemeralHttpClient>,
        archive_iso: Arc<dyn ArchiveAndIsoTooling>,
        atomic_fs: Arc<dyn AtomicFs>,
    ) -> Self {
        let manifest = load_embedded_sources_manifest()
            .expect("embedded sources.manifest.json must be valid");
        Self {
            http_client,
            archive_iso,
            atomic_fs,
            fs_inspector: None,
            host_interface_ips: Vec::new(),
            manifest,
        }
    }

    #[must_use]
    pub fn with_fs_inspector(mut self, fs_inspector: Arc<dyn FsVolumeInspector>) -> Self {
        self.fs_inspector = Some(fs_inspector);
        self
    }

    #[must_use]
    pub fn with_host_interface_ips(mut self, ips: Vec<IpAddr>) -> Self {
        self.host_interface_ips = ips;
        self
    }

    #[must_use]
    pub fn with_manifest(mut self, manifest: SourcesManifest) -> Self {
        self.manifest = manifest;
        self
    }

    /// Probes all host runtime dependencies, checking Dictator's private `roots.runtimes_dir()`
    /// FIRST before standard system paths and `PATH`.
    #[must_use]
    pub fn probe_host_dependencies(&self, roots: &StorageRoots) -> HostDependencyReport {
        let runtimes_dir = roots.runtimes_dir();
        let qemu_dir = runtimes_dir.join("qemu");
        let node_dir = runtimes_dir.join("node");
        let uv_dir = runtimes_dir.join("uv");
        let zstd_dir = runtimes_dir.join("zstd");

        let qemu_system = resolve_qemu_system(&qemu_dir);
        let qemu_img = resolve_qemu_img(&qemu_dir);
        let (ovmf_code, ovmf_vars) = resolve_ovmf(&qemu_dir);
        let (accel_mode, hw_accel_available) = probe_host_accel();
        let node_bin = resolve_node_bin(&node_dir);
        let uv_bin = resolve_uv_bin(&uv_dir);
        let zstd_bin = resolve_zstd_bin(&zstd_dir);

        let mut missing_vm_components = Vec::new();
        if qemu_system.is_none() {
            missing_vm_components.push("qemu-system-x86_64".to_string());
        }
        if qemu_img.is_none() {
            missing_vm_components.push("qemu-img".to_string());
        }
        if ovmf_code.is_none() {
            missing_vm_components.push("ovmf".to_string());
        }
        let vm_ready = missing_vm_components.is_empty();

        HostDependencyReport {
            runtimes_dir,
            qemu_system,
            qemu_img,
            ovmf_code,
            ovmf_vars,
            accel_mode,
            hw_accel_available,
            node_bin,
            uv_bin,
            zstd_bin,
            vm_ready,
            missing_vm_components,
        }
    }

    /// Ensures QEMU + `qemu-img` + OVMF are available for VM provisioning/execution.
    ///
    /// - Returns immediately if already installed in `roots.runtimes_dir()/qemu` or system paths.
    /// - On Windows: downloads official QEMU installer + `.sha512` via `EphemeralHttpClient`
    ///   (SSRF + HTTPS validated), verifies SHA-512 strictly, and runs silent `/S /D=<runtimes>\qemu`
    ///   with `CREATE_NO_WINDOW`.
    /// - On Linux: returns resolved QEMU+OVMF paths, or builds/invokes a distro `pkexec` install plan
    ///   (returning a structured error with exact distro install command if non-interactive/polkit unavailable).
    pub async fn ensure_vm_runtime(&self, roots: &StorageRoots) -> CoreResult<ResolvedVmRuntime> {
        let report = self.probe_host_dependencies(roots);
        let private_qemu_dir = roots.runtimes_dir().join("qemu");
        if let Some(qemu_system) = report.qemu_system.clone() {
            if report.qemu_img.is_some()
                && report.ovmf_code.is_some()
                && is_windows_qemu_runnable(&qemu_system, report.qemu_img.as_deref())
            {
                let from_private = qemu_system.starts_with(&private_qemu_dir);
                return Ok(ResolvedVmRuntime {
                    qemu_system,
                    qemu_img: report.qemu_img,
                    ovmf_code: report.ovmf_code,
                    ovmf_vars: report.ovmf_vars,
                    accel_mode: report.accel_mode,
                    from_private_runtime: from_private,
                });
            }
            #[cfg(target_os = "windows")]
            if report.qemu_img.is_some() && report.ovmf_code.is_some() {
                tracing::warn!(
                    "Detected broken Windows QEMU installation at {} (failed --version health probe); reinstalling clean runtime",
                    qemu_system.display()
                );
            }
        }

        // Pre-download disk space check (>= 1 GiB free on runtime root; skip if unknown/0).
        if let Some(avail_bytes) = self.probe_free_disk_bytes(&roots.runtimes_dir()).await {
            if avail_bytes > 0 && avail_bytes < MIN_HOST_FREE_FOR_RUNTIME_BYTES {
                let need_gb = MIN_HOST_FREE_FOR_RUNTIME_BYTES as f64 / (1024.0 * 1024.0 * 1024.0);
                let avail_gb = avail_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
                return Err(CoreError::Vm(format!(
                    "Insufficient free disk space: need {need_gb:.1} GB, available {avail_gb:.1} GB"
                )));
            }
        }

        #[cfg(target_os = "windows")]
        {
            self.install_qemu_windows(roots).await
        }

        #[cfg(target_os = "linux")]
        {
            self.install_qemu_linux(roots, &report).await
        }

        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        {
            if let Some(qemu_system) = report.qemu_system {
                let from_private = qemu_system.starts_with(&private_qemu_dir);
                return Ok(ResolvedVmRuntime {
                    qemu_system,
                    qemu_img: report.qemu_img,
                    ovmf_code: report.ovmf_code,
                    ovmf_vars: report.ovmf_vars,
                    accel_mode: report.accel_mode,
                    from_private_runtime: from_private,
                });
            }
            Err(CoreError::NotFound(format!(
                "missing VM runtime components: {}",
                report.missing_vm_components.join(", ")
            )))
        }
    }

    #[cfg(target_os = "windows")]
    async fn install_qemu_windows(&self, roots: &StorageRoots) -> CoreResult<ResolvedVmRuntime> {
        let spec = &self.manifest.host_runtimes.qemu_windows;
        let override_url = std::env::var(&spec.override_env)
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());

        let (installer_bytes, installer_filename) = if let Some(custom_url) = override_url {
            let filename = custom_url
                .rsplit('/')
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or(&spec.installer_filename)
                .to_string();
            let checksum_url = format!("{custom_url}.sha512");
            let checksum_bytes = self
                .download_official_https(&checksum_url, CHECKSUM_TIMEOUT_MS)
                .await?;
            let checksum_text = String::from_utf8(checksum_bytes).map_err(|e| {
                CoreError::Security(format!("QEMU .sha512 manifest is not valid UTF-8: {e}"))
            })?;
            let expected_sha512 = parse_checksum_file(&checksum_text, &filename, 128)?;
            let bytes = self
                .download_official_https(&custom_url, DOWNLOAD_TIMEOUT_MS)
                .await?;
            verify_sha512_hex(&bytes, &expected_sha512)?;
            (bytes, filename)
        } else {
            // 4-tier self-healing download:
            //   1) Primary verified pinned URL (20260811, 0 missing transitive DLLs)
            //   2) Year-archive fallback (if distinct from primary URL)
            //   3) Verified clean backup build (20251224, 0 missing transitive DLLs)
            //   4) Live index discovery on mirror_base_url (last resort)
            let mut candidates: Vec<(String, String, String, Option<String>)> = vec![(
                spec.installer_url.clone(),
                spec.checksum_url.clone(),
                spec.installer_filename.clone(),
                spec.expected_sha512.clone(),
            )];
            if let Some((arch_exe, arch_sha)) = build_weilnetz_archive_fallback_urls(
                &spec.mirror_base_url,
                &spec.version,
                &spec.installer_filename,
            ) {
                if arch_exe != spec.installer_url {
                    candidates.push((
                        arch_exe,
                        arch_sha,
                        spec.installer_filename.clone(),
                        spec.expected_sha512.clone(),
                    ));
                }
            }
            const BACKUP_QEMU_EXE_URL: &str =
                "https://qemu.weilnetz.de/w64/2025/qemu-w64-setup-20251224.exe";
            const BACKUP_QEMU_SHA_URL: &str =
                "https://qemu.weilnetz.de/w64/2025/qemu-w64-setup-20251224.sha512";
            const BACKUP_QEMU_FILENAME: &str = "qemu-w64-setup-20251224.exe";
            const BACKUP_QEMU_SHA512: &str = "f37d9ee8f498879b7ca92a9959d30ce7971f9894f584de574f2ac6f5ba925a7265e9d8556d0f56bc75e4e384fc7cac6baed78a89c2e42cdbef109724f01ec16c";
            if !candidates.iter().any(|(u, _, _, _)| u == BACKUP_QEMU_EXE_URL) {
                candidates.push((
                    BACKUP_QEMU_EXE_URL.to_string(),
                    BACKUP_QEMU_SHA_URL.to_string(),
                    BACKUP_QEMU_FILENAME.to_string(),
                    Some(BACKUP_QEMU_SHA512.to_string()),
                ));
            }

            let mut downloaded: Option<(Vec<u8>, String)> = None;
            let mut last_err: Option<CoreError> = None;

            for (exe_url, sha_url, fname, pinned_sha) in candidates {
                match self
                    .download_and_verify_windows_qemu(&exe_url, &sha_url, &fname, pinned_sha.as_deref())
                    .await
                {
                    Ok(bytes) => {
                        downloaded = Some((bytes, fname));
                        break;
                    }
                    Err(err) => {
                        last_err = Some(err);
                    }
                }
            }

            if downloaded.is_none() {
                if let Ok(index_bytes) = self
                    .download_official_https(&spec.mirror_base_url, CHECKSUM_TIMEOUT_MS)
                    .await
                {
                    let index_html = String::from_utf8_lossy(&index_bytes);
                    if let Some(latest_fname) = extract_latest_weilnetz_installer_filename(&index_html)
                    {
                        let base = spec.mirror_base_url.trim_end_matches('/');
                        let latest_exe_url = format!("{base}/{latest_fname}");
                        let latest_sha_url = format!(
                            "{base}/{}.sha512",
                            latest_fname.trim_end_matches(".exe")
                        );
                        match self
                            .download_and_verify_windows_qemu(
                                &latest_exe_url,
                                &latest_sha_url,
                                &latest_fname,
                                None,
                            )
                            .await
                        {
                            Ok(bytes) => {
                                downloaded = Some((bytes, latest_fname));
                            }
                            Err(err) => {
                                last_err = Some(err);
                            }
                        }
                    }
                }
            }

            downloaded.ok_or_else(|| {
                last_err.unwrap_or_else(|| {
                    CoreError::Vm("failed to download official Windows QEMU installer".into())
                })
            })?
        };

        let runtimes_dir = roots.runtimes_dir();
        let qemu_install_dir = runtimes_dir.join("qemu");
        self.ensure_dir_0700(&runtimes_dir).await?;
        if qemu_install_dir.exists() {
            let _ = tokio::fs::remove_dir_all(&qemu_install_dir).await;
        }
        self.ensure_dir_0700(&qemu_install_dir).await?;

        let installer_path = runtimes_dir.join(&installer_filename);
        self.write_atomic_0600(&installer_path, &installer_bytes)
            .await?;

        let nsis_params = format_nsis_silent_install_params(&qemu_install_dir);
        let install_res = run_windows_installer_elevated(&installer_path, &nsis_params).await;

        let _ = tokio::fs::remove_file(&installer_path).await;
        install_res?;

        let after = self.probe_host_dependencies(roots);
        let qemu_system = after.qemu_system.ok_or_else(|| {
            CoreError::Vm(format!(
                "QEMU installer succeeded but qemu-system-x86_64.exe not found in {}",
                qemu_install_dir.display()
            ))
        })?;
        if !is_windows_qemu_runnable(&qemu_system, after.qemu_img.as_deref()) {
            return Err(CoreError::Vm(format!(
                "QEMU installed at {} failed startup self-test (--version); missing runtime DLLs or corrupted install",
                qemu_system.display()
            )));
        }
        let from_private = qemu_system.starts_with(&qemu_install_dir);
        Ok(ResolvedVmRuntime {
            qemu_system,
            qemu_img: after.qemu_img,
            ovmf_code: after.ovmf_code,
            ovmf_vars: after.ovmf_vars,
            accel_mode: after.accel_mode,
            from_private_runtime: from_private,
        })
    }

    #[cfg(target_os = "windows")]
    async fn download_and_verify_windows_qemu(
        &self,
        exe_url: &str,
        sha_url: &str,
        filename: &str,
        pinned_sha512: Option<&str>,
    ) -> CoreResult<Vec<u8>> {
        let expected_sha512 = match self.download_official_https(sha_url, CHECKSUM_TIMEOUT_MS).await
        {
            Ok(checksum_bytes) => {
                let checksum_text = String::from_utf8(checksum_bytes).map_err(|e| {
                    CoreError::Security(format!("QEMU .sha512 manifest is not valid UTF-8: {e}"))
                })?;
                parse_checksum_file(&checksum_text, filename, 128)?
            }
            Err(err) => {
                if let Some(pin) = pinned_sha512.filter(|s| !s.trim().is_empty()) {
                    pin.trim().to_string()
                } else {
                    return Err(err);
                }
            }
        };

        let installer_bytes = self
            .download_official_https(exe_url, DOWNLOAD_TIMEOUT_MS)
            .await?;
        verify_sha512_hex(&installer_bytes, &expected_sha512)?;
        Ok(installer_bytes)
    }

    #[cfg(target_os = "linux")]
    async fn install_qemu_linux(
        &self,
        roots: &StorageRoots,
        initial: &HostDependencyReport,
    ) -> CoreResult<ResolvedVmRuntime> {
        let Some((distro_key, cmd_args)) = self.detect_linux_qemu_install_plan() else {
            return Err(CoreError::Vm(format!(
                "Missing Linux VM dependencies ({}) and no supported package manager (pacman/apt/dnf/zypper) detected. Install QEMU and OVMF manually from {}.",
                initial.missing_vm_components.join(", "),
                self.manifest.host_runtimes.qemu_linux.upstream_url
            )));
        };

        let pretty_cmd = cmd_args.join(" ");
        let has_display = std::env::var_os("DISPLAY").is_some()
            || std::env::var_os("WAYLAND_DISPLAY").is_some();
        let pkexec_bin = find_in_path("pkexec");

        if !has_display || pkexec_bin.is_none() {
            return Err(CoreError::Vm(format!(
                "Missing Linux VM dependencies ({}) for {distro_key}. Polkit/pkexec interactive elevation unavailable; please run: sudo {pretty_cmd}",
                initial.missing_vm_components.join(", ")
            )));
        }

        let pkexec = pkexec_bin.expect("checked above");
        let exec_args: Vec<String> = if distro_key == "apt" {
            vec![
                "sh".into(),
                "-c".into(),
                format!("apt-get update && {pretty_cmd}"),
            ]
        } else {
            cmd_args.clone()
        };
        let status = tokio::process::Command::new(pkexec)
            .args(&exec_args)
            .status()
            .await
            .map_err(|e| {
                CoreError::Vm(format!(
                    "Failed to invoke pkexec for `{pretty_cmd}`: {e}"
                ))
            })?;

        if !status.success() {
            return Err(CoreError::Vm(format!(
                "pkexec install (`{pretty_cmd}`) exited with status {status}"
            )));
        }

        let after = self.probe_host_dependencies(roots);
        let qemu_system = after.qemu_system.ok_or_else(|| {
            CoreError::Vm(format!(
                "Package install (`{pretty_cmd}`) finished, but qemu-system-x86_64 is still missing"
            ))
        })?;
        let private_qemu_dir = roots.runtimes_dir().join("qemu");
        Ok(ResolvedVmRuntime {
            from_private_runtime: qemu_system.starts_with(&private_qemu_dir),
            qemu_system,
            qemu_img: after.qemu_img,
            ovmf_code: after.ovmf_code,
            ovmf_vars: after.ovmf_vars,
            accel_mode: after.accel_mode,
        })
    }

    /// Detects the active Linux package manager (`pacman`, `apt`, `dnf`, `zypper`) and returns
    /// the pinned official package install command from `sources.manifest.json`.
    #[must_use]
    pub fn detect_linux_qemu_install_plan(&self) -> Option<(String, Vec<String>)> {
        let cmds = &self.manifest.host_runtimes.qemu_linux.distro_install_commands;
        for (key, binary) in [
            ("pacman", "pacman"),
            ("apt", "apt-get"),
            ("dnf", "dnf"),
            ("zypper", "zypper"),
        ] {
            if find_in_path(binary).is_some() {
                if let Some(args) = cmds.get(key) {
                    if !args.is_empty() {
                        return Some((key.to_string(), args.clone()));
                    }
                }
            }
        }
        None
    }

    /// Ensures private Node.js LTS and/or `uv` binaries exist in `roots.runtimes_dir()/{node,uv}`.
    ///
    /// Downloads from official mirrors via `EphemeralHttpClient`, verifies SHA-256 strictly against
    /// `SHASUMS256.txt` / `.sha256`, and extracts safely via `archive_iso.extract_archive_safe`.
    pub async fn ensure_mcp_runtimes(
        &self,
        roots: &StorageRoots,
        need_node: bool,
        need_uv: bool,
    ) -> CoreResult<PrivateRuntimePaths> {
        let runtimes_dir = roots.runtimes_dir();
        self.ensure_dir_0700(&runtimes_dir).await?;

        let node_dir = runtimes_dir.join("node");
        let uv_dir = runtimes_dir.join("uv");

        let mut node_bin = resolve_private_node_bin(&node_dir);
        let mut uv_bin = resolve_private_uv_bin(&uv_dir);

        if need_node && node_bin.is_none() {
            let spec = &self.manifest.host_runtimes.node_lts;
            let (archive_name, archive_url) = if cfg!(target_os = "windows") {
                (&spec.windows_archive, &spec.windows_url)
            } else {
                (&spec.linux_archive, &spec.linux_url)
            };

            let sums_bytes = self
                .download_official_https(&spec.checksums_url, CHECKSUM_TIMEOUT_MS)
                .await?;
            let sums_text = String::from_utf8(sums_bytes).map_err(|e| {
                CoreError::Security(format!("Node SHASUMS256.txt is not valid UTF-8: {e}"))
            })?;
            let expected_sha256 = parse_checksum_file(&sums_text, archive_name, 64)?;

            let archive_bytes = self
                .download_official_https(archive_url, DOWNLOAD_TIMEOUT_MS)
                .await?;
            verify_sha256_hex(&archive_bytes, &expected_sha256)?;

            self.ensure_dir_0700(&node_dir).await?;
            let archive_path = runtimes_dir.join(archive_name);
            self.write_atomic_0600(&archive_path, &archive_bytes)
                .await?;

            let extracted = self
                .archive_iso
                .extract_archive_safe(&archive_path, &node_dir, 300)
                .await?;
            let _ = tokio::fs::remove_file(&archive_path).await;

            node_bin = resolve_private_node_bin(&node_dir).or_else(|| {
                extracted
                    .into_iter()
                    .find(|p| is_matching_binary_name(p, &["node", "node.exe"]))
            });
            if node_bin.is_none() {
                node_bin = Some(default_node_bin_path(&node_dir));
            }
        }

        if need_uv && uv_bin.is_none() {
            let spec = &self.manifest.host_runtimes.uv;
            let (archive_name, archive_url, checksum_url) = if cfg!(target_os = "windows") {
                (
                    &spec.windows_archive,
                    &spec.windows_url,
                    &spec.windows_checksum_url,
                )
            } else {
                (&spec.linux_archive, &spec.linux_url, &spec.linux_checksum_url)
            };

            let sums_bytes = self
                .download_official_https(checksum_url, CHECKSUM_TIMEOUT_MS)
                .await?;
            let sums_text = String::from_utf8(sums_bytes).map_err(|e| {
                CoreError::Security(format!("uv .sha256 manifest is not valid UTF-8: {e}"))
            })?;
            let expected_sha256 = parse_checksum_file(&sums_text, archive_name, 64)?;

            let archive_bytes = self
                .download_official_https(archive_url, DOWNLOAD_TIMEOUT_MS)
                .await?;
            verify_sha256_hex(&archive_bytes, &expected_sha256)?;

            self.ensure_dir_0700(&uv_dir).await?;
            let archive_path = runtimes_dir.join(archive_name);
            self.write_atomic_0600(&archive_path, &archive_bytes)
                .await?;

            let extracted = self
                .archive_iso
                .extract_archive_safe(&archive_path, &uv_dir, 300)
                .await?;
            let _ = tokio::fs::remove_file(&archive_path).await;

            uv_bin = resolve_private_uv_bin(&uv_dir).or_else(|| {
                extracted
                    .into_iter()
                    .find(|p| is_matching_binary_name(p, &["uv", "uv.exe"]))
            });
            if uv_bin.is_none() {
                uv_bin = Some(default_uv_bin_path(&uv_dir));
            }
        }

        Ok(PrivateRuntimePaths { node_bin, uv_bin })
    }

    /// Downloads & strictly SHA-256-verifies official Windows `zstd` archive into
    /// `roots.runtimes_dir()/zstd` and returns the path to `zstd.exe`.
    pub async fn ensure_zstd_windows(&self, roots: &StorageRoots) -> CoreResult<PathBuf> {
        let runtimes_dir = roots.runtimes_dir();
        let zstd_dir = runtimes_dir.join("zstd");
        if let Some(existing) = resolve_private_zstd_bin(&zstd_dir) {
            return Ok(existing);
        }

        let spec = &self.manifest.host_runtimes.zstd_windows;
        let expected_sha256 = if let Some(pinned) = spec
            .expected_sha256
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            pinned.to_string()
        } else {
            let sums_bytes = self
                .download_official_https(&spec.checksum_url, CHECKSUM_TIMEOUT_MS)
                .await?;
            let sums_text = String::from_utf8(sums_bytes).map_err(|e| {
                CoreError::Security(format!("zstd .sha256 manifest is not valid UTF-8: {e}"))
            })?;
            parse_checksum_file(&sums_text, &spec.archive_name, 64)?
        };

        let archive_bytes = self
            .download_official_https(&spec.archive_url, DOWNLOAD_TIMEOUT_MS)
            .await?;
        verify_sha256_hex(&archive_bytes, &expected_sha256)?;

        self.ensure_dir_0700(&runtimes_dir).await?;
        self.ensure_dir_0700(&zstd_dir).await?;
        let archive_path = runtimes_dir.join(&spec.archive_name);
        self.write_atomic_0600(&archive_path, &archive_bytes)
            .await?;

        let extracted = self
            .archive_iso
            .extract_archive_safe(&archive_path, &zstd_dir, 300)
            .await?;
        let _ = tokio::fs::remove_file(&archive_path).await;

        let resolved = resolve_private_zstd_bin(&zstd_dir)
            .or_else(|| {
                extracted
                    .into_iter()
                    .find(|p| is_matching_binary_name(p, &["zstd.exe", "zstd"]))
            })
            .unwrap_or_else(|| zstd_dir.join("zstd.exe"));

        Ok(resolved)
    }

    async fn probe_free_disk_bytes(&self, path: &Path) -> Option<u64> {
        if let Some(insp) = &self.fs_inspector {
            if let Ok(caps) = insp.inspect_volume(path).await {
                return Some(caps.free_bytes);
            }
        }
        probe_os_free_disk_bytes(path).await
    }

    async fn ensure_dir_0700(&self, dir: &Path) -> CoreResult<()> {
        tokio::fs::create_dir_all(dir).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = tokio::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).await;
        }
        let _ = self.atomic_fs.set_owner_only_acl(dir, true).await;
        Ok(())
    }

    async fn write_atomic_0600(&self, path: &Path, bytes: &[u8]) -> CoreResult<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                self.ensure_dir_0700(parent).await?;
            }
        }
        let tmp = path.with_extension(format!("tmp.{}", uuid::Uuid::new_v4()));
        tokio::fs::write(&tmp, bytes).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = tokio::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)).await;
        }
        let _ = self.atomic_fs.set_owner_only_acl(&tmp, false).await;
        match self.atomic_fs.atomic_replace(&tmp, path).await {
            Ok(()) => {}
            Err(dictator_liberated_platform_common::PlatformError::NotFound(_)) if tmp.exists() => {
                tokio::fs::rename(&tmp, path).await?;
            }
            Err(e) => {
                let _ = tokio::fs::remove_file(&tmp).await;
                return Err(e.into());
            }
        }
        Ok(())
    }

    async fn download_official_https(&self, raw_url: &str, timeout_ms: u64) -> CoreResult<Vec<u8>> {
        let validated = validate_official_https_url(raw_url, &self.host_interface_ips)?;
        let mut last_err: Option<CoreError> = None;
        for attempt in 0..3u32 {
            let req = EphemeralHttpRequest {
                method: HttpMethod::Get,
                url: validated.to_string(),
                headers: BTreeMap::new(),
                body: Vec::new(),
                timeout_ms,
                follow_redirects: true,
                verify_remote_ip_within_ms: Some(3_000),
            };
            match self.http_client.send_request(req).await {
                Ok(resp) => {
                    if resp.status >= 200 && resp.status < 300 {
                        return Ok(resp.body);
                    }
                    let err = CoreError::Vm(format!(
                        "official mirror download failed ({validated}): HTTP {}",
                        resp.status
                    ));
                    // Do not retry deterministic 4xx client errors (e.g. 404).
                    if resp.status >= 400 && resp.status < 500 {
                        return Err(err);
                    }
                    last_err = Some(err);
                }
                Err(err) => {
                    last_err = Some(err.into());
                }
            }
            if attempt < 2 {
                tokio::time::sleep(std::time::Duration::from_millis(800)).await;
            }
        }
        Err(last_err.unwrap_or_else(|| {
            CoreError::Vm(format!("official mirror download failed ({validated})"))
        }))
    }
}

/// Validates that a Windows QEMU `.exe` binary actually launches (`--version` exits 0)
/// without triggering a Windows System Error modal popup (`SEM_FAILCRITICALERRORS`).
/// Always returns `true` on non-Windows hosts or for non-`.exe` unit-test stubs.
#[must_use]
pub fn is_windows_qemu_runnable(qemu_system: &Path, qemu_img: Option<&Path>) -> bool {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (qemu_system, qemu_img);
        true
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Stdio;

        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const SEM_FAILCRITICALERRORS: u32 = 0x0001;
        const SEM_NOGPFAULTERRORBOX: u32 = 0x0002;

        #[link(name = "kernel32")]
        extern "system" {
            fn SetErrorMode(u_mode: u32) -> u32;
        }

        struct ErrorModeGuard(u32);
        impl Drop for ErrorModeGuard {
            fn drop(&mut self) {
                unsafe {
                    let _ = SetErrorMode(self.0);
                }
            }
        }

        if !qemu_system
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
        {
            return true;
        }

        let probe_bin = |bin: &Path| -> bool {
            let prev_mode = unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX) };
            let _guard = ErrorModeGuard(prev_mode);
            let mut cmd = std::process::Command::new(bin);
            cmd.arg("--version")
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            if let Some(dir) = bin.parent() {
                cmd.current_dir(dir);
                let mut paths = vec![dir.to_path_buf()];
                if let Some(existing) = std::env::var_os("PATH") {
                    paths.extend(std::env::split_paths(&existing));
                }
                if let Ok(joined) = std::env::join_paths(paths) {
                    cmd.env("PATH", joined);
                }
            }
            matches!(cmd.output(), Ok(out) if out.status.success())
        };

        if !probe_bin(qemu_system) {
            return false;
        }
        if let Some(img) = qemu_img {
            if img
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
                && !probe_bin(img)
            {
                return false;
            }
        }
        true
    }
}

/// Formats NSIS silent install parameters (`/S /D=<path>`).
/// Per NSIS rules, `/D=` MUST be the last argument and MUST NOT be quoted even when the path contains spaces.
#[must_use]
pub fn format_nsis_silent_install_params(install_dir: &Path) -> String {
    let raw = install_dir.display().to_string();
    let cleaned = raw.strip_prefix(r"\\?\").unwrap_or(&raw).trim();
    format!("/S /D={cleaned}")
}

/// Builds Stefan Weil's year-archive fallback URLs (`/w64/<YYYY>/<filename>` + `.sha512`)
/// used if the pinned build has been rotated out of `/w64/` root.
#[must_use]
pub fn build_weilnetz_archive_fallback_urls(
    mirror_base: &str,
    version: &str,
    filename: &str,
) -> Option<(String, String)> {
    let year: String = version.trim().chars().take(4).collect();
    if year.len() != 4 || !year.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let base = mirror_base.trim_end_matches('/');
    let exe_url = format!("{base}/{year}/{filename}");
    let sha_url = format!("{base}/{year}/{}.sha512", filename.trim_end_matches(".exe"));
    Some((exe_url, sha_url))
}

/// Extracts the lexicographically newest `qemu-w64-setup-YYYYMMDD.exe` filename from a Weilnetz directory listing.
#[must_use]
pub fn extract_latest_weilnetz_installer_filename(index_html: &str) -> Option<String> {
    const PREFIX: &str = "qemu-w64-setup-";
    const SUFFIX: &str = ".exe";
    let mut newest: Option<String> = None;
    let bytes = index_html.as_bytes();
    let mut i = 0usize;
    while i + PREFIX.len() + 8 + SUFFIX.len() <= bytes.len() {
        if index_html[i..].starts_with(PREFIX) {
            let digits_start = i + PREFIX.len();
            let digits_end = digits_start + 8;
            if bytes[digits_start..digits_end]
                .iter()
                .all(|b| b.is_ascii_digit())
                && index_html[digits_end..].starts_with(SUFFIX)
            {
                let candidate = &index_html[i..digits_end + SUFFIX.len()];
                if newest.as_deref().is_none_or(|cur| candidate > cur) {
                    newest = Some(candidate.to_string());
                }
                i = digits_end + SUFFIX.len();
                continue;
            }
        }
        i += 1;
    }
    newest
}

/// Exact Win32 `SHELLEXECUTEINFOW` layout (112 bytes on 64-bit targets) for UAC elevation (`"runas"`).
#[repr(C)]
#[allow(dead_code)]
pub(crate) struct ShellExecuteInfoW {
    pub cb_size: u32,
    pub f_mask: u32,
    pub hwnd: *mut core::ffi::c_void,
    pub lp_verb: *const u16,
    pub lp_file: *const u16,
    pub lp_parameters: *const u16,
    pub lp_directory: *const u16,
    pub n_show: i32,
    pub h_inst_app: *mut core::ffi::c_void,
    pub lp_id_list: *mut core::ffi::c_void,
    pub lp_class: *const u16,
    pub hkey_class: *mut core::ffi::c_void,
    pub dw_hot_key: u32,
    pub h_icon_or_monitor: *mut core::ffi::c_void,
    pub h_process: *mut core::ffi::c_void,
}

#[cfg(target_os = "windows")]
async fn run_windows_installer_elevated(installer_path: &Path, params: &str) -> CoreResult<()> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    const SEE_MASK_NOCLOSEPROCESS: u32 = 0x0000_0040;
    const SEE_MASK_NOASYNC: u32 = 0x0000_0100;
    const SW_HIDE: i32 = 0;
    const ERROR_CANCELLED: u32 = 1223;
    const WAIT_OBJECT_0: u32 = 0;
    const INSTALL_TIMEOUT_MS: u32 = 300_000;

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteExW(p_exec_info: *mut ShellExecuteInfoW) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn WaitForSingleObject(h_handle: *mut core::ffi::c_void, dw_milliseconds: u32) -> u32;
        fn GetExitCodeProcess(h_process: *mut core::ffi::c_void, lp_exit_code: *mut u32) -> i32;
        fn CloseHandle(h_object: *mut core::ffi::c_void) -> i32;
        fn GetLastError() -> u32;
    }

    let file_wide: Vec<u16> = installer_path
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    let params_wide: Vec<u16> = OsStr::new(params).encode_wide().chain(Some(0)).collect();
    let verb_wide: Vec<u16> = OsStr::new("runas").encode_wide().chain(Some(0)).collect();

    tokio::task::spawn_blocking(move || -> CoreResult<()> {
        let mut sei = ShellExecuteInfoW {
            cb_size: core::mem::size_of::<ShellExecuteInfoW>() as u32,
            f_mask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
            hwnd: core::ptr::null_mut(),
            lp_verb: verb_wide.as_ptr(),
            lp_file: file_wide.as_ptr(),
            lp_parameters: params_wide.as_ptr(),
            lp_directory: core::ptr::null(),
            n_show: SW_HIDE,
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
                return Err(CoreError::Vm(
                    "Windows UAC prompt was cancelled by user while installing QEMU".into(),
                ));
            }
            return Err(CoreError::Vm(format!(
                "ShellExecuteExW(runas) failed to launch QEMU installer (Win32 error {err_code})"
            )));
        }

        if sei.h_process.is_null() {
            return Ok(());
        }

        let wait_res = unsafe { WaitForSingleObject(sei.h_process, INSTALL_TIMEOUT_MS) };
        let mut exit_code: u32 = 1;
        let got_exit = if wait_res == WAIT_OBJECT_0 {
            unsafe { GetExitCodeProcess(sei.h_process, &mut exit_code) != 0 }
        } else {
            false
        };
        unsafe {
            let _ = CloseHandle(sei.h_process);
        }

        if wait_res != WAIT_OBJECT_0 {
            return Err(CoreError::Vm(
                "QEMU elevated installer timed out waiting for completion".into(),
            ));
        }
        if !got_exit || exit_code != 0 {
            return Err(CoreError::Vm(format!(
                "QEMU elevated installer exited with code {exit_code}"
            )));
        }
        Ok(())
    })
    .await
    .map_err(|e| CoreError::Vm(format!("elevated installer task failed: {e}")))?
}

fn is_matching_binary_name(path: &Path, names: &[&str]) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|fname| names.iter().any(|target| fname.eq_ignore_ascii_case(target)))
}

fn default_node_bin_path(node_dir: &Path) -> PathBuf {
    if cfg!(target_os = "windows") {
        node_dir.join("node.exe")
    } else {
        node_dir.join("bin").join("node")
    }
}

fn default_uv_bin_path(uv_dir: &Path) -> PathBuf {
    if cfg!(target_os = "windows") {
        uv_dir.join("uv.exe")
    } else {
        uv_dir.join("uv")
    }
}

pub(crate) fn find_in_path(binary: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(binary);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn find_first_file_in_tree(root: &Path, target_names: &[&str], max_depth: usize) -> Option<PathBuf> {
    if !root.is_dir() {
        return None;
    }
    for name in target_names {
        let direct = root.join(name);
        if direct.is_file() {
            return Some(direct);
        }
    }
    if max_depth == 0 {
        return None;
    }
    let entries = std::fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_first_file_in_tree(&path, target_names, max_depth - 1) {
                return Some(found);
            }
        }
    }
    None
}

fn resolve_qemu_system(private_qemu_dir: &Path) -> Option<PathBuf> {
    let private_candidates = [
        private_qemu_dir.join("qemu-system-x86_64.exe"),
        private_qemu_dir.join("qemu-system-x86_64"),
        private_qemu_dir.join("bin").join("qemu-system-x86_64"),
        private_qemu_dir.join("bin").join("qemu-system-x86_64.exe"),
    ];
    for c in private_candidates {
        if c.is_file() {
            return Some(c);
        }
    }

    #[cfg(target_os = "windows")]
    {
        for sys in [
            r"C:\Program Files\qemu\qemu-system-x86_64.exe",
            r"C:\Program Files (x86)\qemu\qemu-system-x86_64.exe",
        ] {
            let p = PathBuf::from(sys);
            if p.is_file() {
                return Some(p);
            }
        }
        return find_in_path("qemu-system-x86_64.exe")
            .or_else(|| find_in_path("qemu-system-x86_64"));
    }

    #[cfg(not(target_os = "windows"))]
    {
        find_in_path("qemu-system-x86_64")
    }
}

fn resolve_qemu_img(private_qemu_dir: &Path) -> Option<PathBuf> {
    let private_candidates = [
        private_qemu_dir.join("qemu-img.exe"),
        private_qemu_dir.join("qemu-img"),
        private_qemu_dir.join("bin").join("qemu-img"),
        private_qemu_dir.join("bin").join("qemu-img.exe"),
    ];
    for c in private_candidates {
        if c.is_file() {
            return Some(c);
        }
    }

    #[cfg(target_os = "windows")]
    {
        for sys in [
            r"C:\Program Files\qemu\qemu-img.exe",
            r"C:\Program Files (x86)\qemu\qemu-img.exe",
        ] {
            let p = PathBuf::from(sys);
            if p.is_file() {
                return Some(p);
            }
        }
        return find_in_path("qemu-img.exe").or_else(|| find_in_path("qemu-img"));
    }

    #[cfg(not(target_os = "windows"))]
    {
        find_in_path("qemu-img")
    }
}

fn resolve_ovmf(private_qemu_dir: &Path) -> (Option<PathBuf>, Option<PathBuf>) {
    let share = private_qemu_dir.join("share");
    let private_pairs = [
        (share.join("edk2-x86_64-code.fd"), share.join("edk2-i386-vars.fd")),
        (share.join("OVMF_CODE.4m.fd"), share.join("OVMF_VARS.4m.fd")),
        (share.join("OVMF_CODE.fd"), share.join("OVMF_VARS.fd")),
        (
            share.join("edk2").join("x64").join("OVMF_CODE.4m.fd"),
            share.join("edk2").join("x64").join("OVMF_VARS.4m.fd"),
        ),
        (
            share.join("edk2").join("x64").join("OVMF_CODE.fd"),
            share.join("edk2").join("x64").join("OVMF_VARS.fd"),
        ),
    ];
    for (code, vars) in private_pairs {
        if code.is_file() {
            let vars_opt = vars.is_file().then_some(vars);
            return (Some(code), vars_opt);
        }
    }

    #[cfg(target_os = "windows")]
    {
        let sys_pairs = [
            (
                r"C:\Program Files\qemu\share\edk2-x86_64-code.fd",
                r"C:\Program Files\qemu\share\edk2-i386-vars.fd",
            ),
            (
                r"C:\Program Files (x86)\qemu\share\edk2-x86_64-code.fd",
                r"C:\Program Files (x86)\qemu\share\edk2-i386-vars.fd",
            ),
        ];
        for (code, vars) in sys_pairs {
            let c = PathBuf::from(code);
            if c.is_file() {
                let v = PathBuf::from(vars);
                return (Some(c), v.is_file().then_some(v));
            }
        }
        return (None, None);
    }

    #[cfg(not(target_os = "windows"))]
    {
        let sys_pairs = [
            (
                "/usr/share/edk2/x64/OVMF_CODE.4m.fd",
                "/usr/share/edk2/x64/OVMF_VARS.4m.fd",
            ),
            (
                "/usr/share/edk2/x64/OVMF_CODE.fd",
                "/usr/share/edk2/x64/OVMF_VARS.fd",
            ),
            (
                "/usr/share/OVMF/OVMF_CODE_4M.fd",
                "/usr/share/OVMF/OVMF_VARS_4M.fd",
            ),
            ("/usr/share/OVMF/OVMF_CODE.fd", "/usr/share/OVMF/OVMF_VARS.fd"),
            (
                "/usr/share/edk2/ovmf/OVMF_CODE.fd",
                "/usr/share/edk2/ovmf/OVMF_VARS.fd",
            ),
            ("/usr/share/qemu/OVMF.fd", "/usr/share/qemu/OVMF_VARS.fd"),
        ];
        for (code, vars) in sys_pairs {
            let c = PathBuf::from(code);
            if c.is_file() {
                let v = PathBuf::from(vars);
                return (Some(c), v.is_file().then_some(v));
            }
        }
        (None, None)
    }
}

fn probe_host_accel() -> (String, bool) {
    #[cfg(target_os = "linux")]
    {
        let kvm_ok = Path::new("/dev/kvm").exists()
            && std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open("/dev/kvm")
                .is_ok();
        if kvm_ok {
            ("kvm".to_string(), true)
        } else {
            ("tcg".to_string(), false)
        }
    }

    #[cfg(target_os = "windows")]
    {
        let sys_root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
        let dll = PathBuf::from(sys_root)
            .join("System32")
            .join("WinHvPlatform.dll");
        if dll.is_file() {
            ("whpx".to_string(), true)
        } else {
            ("tcg".to_string(), false)
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        ("tcg".to_string(), false)
    }
}

fn resolve_private_node_bin(node_dir: &Path) -> Option<PathBuf> {
    let direct = [
        node_dir.join("node.exe"),
        node_dir.join("node"),
        node_dir.join("bin").join("node"),
        node_dir.join("bin").join("node.exe"),
    ];
    for c in direct {
        if c.is_file() {
            return Some(c);
        }
    }
    find_first_file_in_tree(node_dir, &["node.exe", "node"], 2)
}

fn resolve_node_bin(node_dir: &Path) -> Option<PathBuf> {
    resolve_private_node_bin(node_dir)
        .or_else(|| find_in_path("node.exe"))
        .or_else(|| find_in_path("node"))
}

fn resolve_private_uv_bin(uv_dir: &Path) -> Option<PathBuf> {
    let direct = [
        uv_dir.join("uv.exe"),
        uv_dir.join("uv"),
        uv_dir.join("bin").join("uv"),
        uv_dir.join("bin").join("uv.exe"),
    ];
    for c in direct {
        if c.is_file() {
            return Some(c);
        }
    }
    find_first_file_in_tree(uv_dir, &["uv.exe", "uv"], 2)
}

fn resolve_uv_bin(uv_dir: &Path) -> Option<PathBuf> {
    resolve_private_uv_bin(uv_dir)
        .or_else(|| find_in_path("uv.exe"))
        .or_else(|| find_in_path("uv"))
}

fn resolve_private_zstd_bin(zstd_dir: &Path) -> Option<PathBuf> {
    let direct = [
        zstd_dir.join("zstd.exe"),
        zstd_dir.join("zstd"),
        zstd_dir.join("bin").join("zstd"),
        zstd_dir.join("bin").join("zstd.exe"),
    ];
    for c in direct {
        if c.is_file() {
            return Some(c);
        }
    }
    find_first_file_in_tree(zstd_dir, &["zstd.exe", "zstd"], 2)
}

fn resolve_zstd_bin(zstd_dir: &Path) -> Option<PathBuf> {
    resolve_private_zstd_bin(zstd_dir)
        .or_else(|| find_in_path("zstd.exe"))
        .or_else(|| find_in_path("zstd"))
}

async fn probe_os_free_disk_bytes(path: &Path) -> Option<u64> {
    let mut probe = path.to_path_buf();
    while !probe.exists() {
        if !probe.pop() {
            break;
        }
    }
    #[cfg(target_os = "windows")]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;

        #[link(name = "kernel32")]
        extern "system" {
            fn GetDiskFreeSpaceExW(
                lp_directory_name: *const u16,
                lp_free_bytes_available_to_caller: *mut u64,
                lp_total_number_of_bytes: *mut u64,
                lp_total_number_of_free_bytes: *mut u64,
            ) -> i32;
        }

        let target = if probe.as_os_str().is_empty() {
            PathBuf::from(r"C:\")
        } else {
            probe
        };
        let wide: Vec<u16> = OsStr::new(&target)
            .encode_wide()
            .chain(Some(0))
            .collect();
        let mut free_avail: u64 = 0;
        let mut total: u64 = 0;
        let mut total_free: u64 = 0;
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                wide.as_ptr(),
                &mut free_avail,
                &mut total,
                &mut total_free,
            )
        };
        if ok != 0 && total > 0 {
            Some(free_avail)
        } else {
            None
        }
    }
    #[cfg(unix)]
    {
        let target = if probe.as_os_str().is_empty() {
            PathBuf::from("/")
        } else {
            probe
        };
        let out = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            tokio::process::Command::new("df")
                .args(["-Pk"])
                .arg(&target)
                .output(),
        )
        .await
        .ok()?
        .ok()?;
        if !out.status.success() {
            return None;
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        let data_line = stdout.lines().nth(1)?;
        let cols: Vec<&str> = data_line.split_whitespace().collect();
        // POSIX `df -Pk`: Filesystem 1024-blocks Used Available Capacity Mounted-on
        let total_kb = cols.get(1)?.parse::<u64>().ok()?;
        let avail_kb = cols.get(3)?.parse::<u64>().ok()?;
        if total_kb == 0 {
            return None;
        }
        Some(avail_kb.saturating_mul(1024))
    }
    #[cfg(not(any(unix, target_os = "windows")))]
    {
        let _ = probe;
        None
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use dictator_liberated_platform_common::{EphemeralHttpResponse, MockPlatformBundle, PlatformServices};
    use tempfile::tempdir;

    use super::*;

    fn make_manager(bundle: &MockPlatformBundle) -> RuntimeDepsManager {
        RuntimeDepsManager::new(
            bundle.http_client(),
            bundle.archive_iso(),
            bundle.atomic_fs(),
        )
    }

    #[test]
    fn official_https_url_validation_accepts_mirrors_and_rejects_unsafe_urls() {
        let host_ips = vec![IpAddr::V4(Ipv4Addr::new(192, 168, 1, 10))];
        let manifest = load_embedded_sources_manifest().expect("embedded manifest");

        for url in [
            manifest.host_runtimes.qemu_windows.installer_url.as_str(),
            manifest.host_runtimes.qemu_windows.checksum_url.as_str(),
            manifest.host_runtimes.node_lts.checksums_url.as_str(),
            manifest.host_runtimes.node_lts.windows_url.as_str(),
            manifest.host_runtimes.node_lts.linux_url.as_str(),
            manifest.host_runtimes.uv.windows_url.as_str(),
            manifest.host_runtimes.uv.linux_url.as_str(),
            manifest.host_runtimes.zstd_windows.archive_url.as_str(),
            manifest.host_runtimes.vcredist_windows.download_url.as_str(),
            manifest.host_runtimes.ffmpeg.releases_url.as_str(),
        ] {
            assert!(
                validate_official_https_url(url, &host_ips).is_ok(),
                "official mirror URL should validate: {url}"
            );
        }

        // Plain HTTP rejected
        assert!(matches!(
            validate_official_https_url("http://nodejs.org/dist/v22.14.0/SHASUMS256.txt", &host_ips),
            Err(CoreError::Security(_))
        ));
        // Localhost / private IP / non-http schemes rejected by SSRF guard
        assert!(matches!(
            validate_official_https_url("https://127.0.0.1/qemu.exe", &host_ips),
            Err(CoreError::SsrfBlocked(_))
        ));
        assert!(matches!(
            validate_official_https_url("https://localhost/node.tar.gz", &host_ips),
            Err(CoreError::SsrfBlocked(_))
        ));
        assert!(matches!(
            validate_official_https_url("https://169.254.169.254/latest/meta-data", &host_ips),
            Err(CoreError::SsrfBlocked(_))
        ));
        assert!(matches!(
            validate_official_https_url("file:///etc/passwd", &host_ips),
            Err(CoreError::SsrfBlocked(_))
        ));
    }

    #[test]
    fn checksum_parsing_and_strict_sha256_and_sha512_verification() {
        let payload = b"official-runtime-binary-payload-v1";
        let sha256_hex = hex::encode(Sha256::digest(payload));
        let sha512_hex = hex::encode(Sha512::digest(payload));

        let shasums256 = format!(
            "0000000000000000000000000000000000000000000000000000000000000000  other.tar.gz\n\
             {sha256_hex}  node-v22.14.0-linux-x64.tar.gz\n"
        );
        let parsed_256 = parse_checksum_file(&shasums256, "node-v22.14.0-linux-x64.tar.gz", 64)
            .expect("should parse SHA-256 entry");
        assert_eq!(parsed_256, sha256_hex);
        assert!(verify_sha256_hex(payload, &parsed_256).is_ok());

        // Tampered payload MUST fail with CoreError::Security
        let tampered = b"official-runtime-binary-payload-TAMPERED";
        assert!(matches!(
            verify_sha256_hex(tampered, &parsed_256),
            Err(CoreError::Security(_))
        ));

        let sha512_file = format!("{sha512_hex} *qemu-w64-setup-20250422.exe\n");
        let parsed_512 = parse_checksum_file(&sha512_file, "qemu-w64-setup-20250422.exe", 128)
            .expect("should parse SHA-512 entry");
        assert_eq!(parsed_512, sha512_hex);
        assert!(verify_sha512_hex(payload, &parsed_512).is_ok());
        assert!(matches!(
            verify_sha512_hex(tampered, &parsed_512),
            Err(CoreError::Security(_))
        ));

        // Single-hash file without filename also parses cleanly
        let bare = format!("{sha256_hex}\n");
        assert_eq!(
            parse_checksum_file(&bare, "uv-x86_64-unknown-linux-gnu.tar.gz", 64).unwrap(),
            sha256_hex
        );
    }

    #[tokio::test]
    async fn private_runtimes_dir_takes_precedence_in_probe_and_ensure_vm_runtime() {
        let dir = tempdir().unwrap();
        let roots = StorageRoots::resolve_with_env(dir.path(), None, |_| None);
        let qemu_dir = roots.runtimes_dir().join("qemu");
        let qemu_share = qemu_dir.join("share");
        let node_dir = roots.runtimes_dir().join("node").join("bin");
        let uv_dir = roots.runtimes_dir().join("uv");
        let zstd_dir = roots.runtimes_dir().join("zstd");

        std::fs::create_dir_all(&qemu_share).unwrap();
        std::fs::create_dir_all(&node_dir).unwrap();
        std::fs::create_dir_all(&uv_dir).unwrap();
        std::fs::create_dir_all(&zstd_dir).unwrap();

        let priv_qemu = qemu_dir.join("qemu-system-x86_64");
        let priv_qemu_img = qemu_dir.join("qemu-img");
        let priv_ovmf = qemu_share.join("edk2-x86_64-code.fd");
        let priv_node = node_dir.join("node");
        let priv_uv = uv_dir.join("uv");
        let priv_zstd = zstd_dir.join("zstd");

        for f in [
            &priv_qemu,
            &priv_qemu_img,
            &priv_ovmf,
            &priv_node,
            &priv_uv,
            &priv_zstd,
        ] {
            std::fs::write(f, b"stub-binary").unwrap();
        }

        let bundle = MockPlatformBundle::new();
        let mgr = make_manager(&bundle);
        let report = mgr.probe_host_dependencies(&roots);

        assert_eq!(report.runtimes_dir, roots.runtimes_dir());
        assert_eq!(report.qemu_system.as_deref(), Some(priv_qemu.as_path()));
        assert_eq!(report.qemu_img.as_deref(), Some(priv_qemu_img.as_path()));
        assert_eq!(report.ovmf_code.as_deref(), Some(priv_ovmf.as_path()));
        assert_eq!(report.node_bin.as_deref(), Some(priv_node.as_path()));
        assert_eq!(report.uv_bin.as_deref(), Some(priv_uv.as_path()));
        assert_eq!(report.zstd_bin.as_deref(), Some(priv_zstd.as_path()));
        assert!(report.vm_ready);
        assert!(report.missing_vm_components.is_empty());

        let resolved = mgr
            .ensure_vm_runtime(&roots)
            .await
            .expect("private QEMU+OVMF should resolve immediately");
        assert!(resolved.from_private_runtime);
        assert_eq!(resolved.qemu_system, priv_qemu);
        assert_eq!(resolved.qemu_img.as_deref(), Some(priv_qemu_img.as_path()));
        assert_eq!(resolved.ovmf_code.as_deref(), Some(priv_ovmf.as_path()));
    }

    #[tokio::test]
    async fn ensure_mcp_runtimes_and_zstd_verify_sha256_and_reject_tampering() {
        let dir = tempdir().unwrap();
        let roots = StorageRoots::resolve_with_env(dir.path(), None, |_| None);
        let bundle = MockPlatformBundle::new();
        let mgr = make_manager(&bundle);

        let node_bytes = b"fake-node-lts-archive-bytes";
        let node_sha = hex::encode(Sha256::digest(node_bytes));
        let uv_bytes = b"fake-uv-archive-bytes";
        let uv_sha = hex::encode(Sha256::digest(uv_bytes));

        let manifest = load_embedded_sources_manifest().unwrap();
        let node_archive = if cfg!(target_os = "windows") {
            manifest.host_runtimes.node_lts.windows_archive.clone()
        } else {
            manifest.host_runtimes.node_lts.linux_archive.clone()
        };
        let uv_archive = if cfg!(target_os = "windows") {
            manifest.host_runtimes.uv.windows_archive.clone()
        } else {
            manifest.host_runtimes.uv.linux_archive.clone()
        };

        {
            let mut q = bundle.network_http.canned_responses.lock().unwrap();
            // Node SHASUMS256.txt
            q.push_back(EphemeralHttpResponse {
                status: 200,
                headers: BTreeMap::new(),
                body: format!("{node_sha}  {node_archive}\n").into_bytes(),
                resolved_remote_ip: None,
            });
            // Node archive
            q.push_back(EphemeralHttpResponse {
                status: 200,
                headers: BTreeMap::new(),
                body: node_bytes.to_vec(),
                resolved_remote_ip: None,
            });
            // uv .sha256
            q.push_back(EphemeralHttpResponse {
                status: 200,
                headers: BTreeMap::new(),
                body: format!("{uv_sha}  {uv_archive}\n").into_bytes(),
                resolved_remote_ip: None,
            });
            // uv archive
            q.push_back(EphemeralHttpResponse {
                status: 200,
                headers: BTreeMap::new(),
                body: uv_bytes.to_vec(),
                resolved_remote_ip: None,
            });
        }

        let paths = mgr
            .ensure_mcp_runtimes(&roots, true, true)
            .await
            .expect("valid SHA-256 downloads should succeed");
        assert!(paths.node_bin.is_some());
        assert!(paths.uv_bin.is_some());

        // Now test tampered zstd download -> MUST fail with CoreError::Security (pinned SHA-256)
        {
            let mut q = bundle.network_http.canned_responses.lock().unwrap();
            q.push_back(EphemeralHttpResponse {
                status: 200,
                headers: BTreeMap::new(),
                body: b"TAMPERED-zstd-zip".to_vec(),
                resolved_remote_ip: None,
            });
        }

        let err = mgr
            .ensure_zstd_windows(&roots)
            .await
            .expect_err("tampered zstd download must be rejected via pinned SHA-256");
        assert!(matches!(err, CoreError::Security(_)));
    }

    #[test]
    fn windows_qemu_helpers_format_unquoted_nsis_and_parse_weilnetz_fallback() {
        let params = format_nsis_silent_install_params(Path::new(
            r"\\?\C:\Users\John Doe\.dictator-liberated\runtimes\qemu",
        ));
        assert_eq!(
            params,
            r"/S /D=C:\Users\John Doe\.dictator-liberated\runtimes\qemu"
        );
        assert!(!params.contains('"'));

        let (arch_exe, arch_sha) = build_weilnetz_archive_fallback_urls(
            "https://qemu.weilnetz.de/w64/",
            "20260811",
            "qemu-w64-setup-20260811.exe",
        )
        .expect("archive URLs");
        assert_eq!(
            arch_exe,
            "https://qemu.weilnetz.de/w64/2026/qemu-w64-setup-20260811.exe"
        );
        assert_eq!(
            arch_sha,
            "https://qemu.weilnetz.de/w64/2026/qemu-w64-setup-20260811.sha512"
        );

        let manifest = load_embedded_sources_manifest().expect("embedded manifest");
        assert_eq!(manifest.host_runtimes.qemu_windows.version, "20260811");
        assert_eq!(
            manifest.host_runtimes.qemu_windows.installer_url,
            "https://qemu.weilnetz.de/w64/2026/qemu-w64-setup-20260811.exe"
        );
        assert_eq!(
            manifest
                .host_runtimes
                .qemu_windows
                .expected_sha512
                .as_deref()
                .map(str::len),
            Some(128)
        );

        let html = r#"
            <a href="qemu-w64-setup-20261201.exe">old</a>
            <a href="qemu-w64-setup-20261205.exe">new</a>
            <a href="qemu-w64-setup-20261204.exe">mid</a>
        "#;
        assert_eq!(
            extract_latest_weilnetz_installer_filename(html).as_deref(),
            Some("qemu-w64-setup-20261205.exe")
        );

        #[cfg(target_pointer_width = "64")]
        assert_eq!(core::mem::size_of::<ShellExecuteInfoW>(), 112);
    }
}
