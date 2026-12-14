use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dictator_liberated_platform_common::{EphemeralHttpClient, EphemeralHttpRequest, HttpMethod};
use dictator_liberated_telegram::{TelegramError, TelegramTransport, TelegramTransportKind};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config::StorageRoots;
use crate::error::{CoreError, CoreResult};
use crate::persistence::PersistenceManager;
use crate::ssrf::SsrfGuard;

pub const GOLDEN_BASE_MIN_BYTES: u64 = 1;
pub const GOLDEN_BASE_MAX_RAW_BYTES: u64 = 64 * 1024 * 1024 * 1024; // 64 GiB
pub const GOLDEN_BASE_MAX_ARCHIVE_BYTES: u64 = 16 * 1024 * 1024 * 1024; // 16 GiB
pub const GOLDEN_FETCH_TIMEOUT_MS: u64 = 30_000;
pub const GOLDEN_MAX_ATTEMPTS: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GoldenLayerKind {
    GoldenBase,
    MemoryPack,
    ToolboxPack,
    OpencodePack,
}

impl GoldenLayerKind {
    pub const ALL: [Self; 4] = [
        Self::GoldenBase,
        Self::MemoryPack,
        Self::ToolboxPack,
        Self::OpencodePack,
    ];

    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Self::GoldenBase => "golden-base",
            Self::MemoryPack => "memory-pack",
            Self::ToolboxPack => "toolbox-pack",
            Self::OpencodePack => "opencode-pack",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoldenMember {
    pub name: String,
    pub size_bytes: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoldenLayerManifest {
    pub layer: GoldenLayerKind,
    pub arch: String,
    pub build_number: u64,
    pub content_fingerprint: String,
    pub archive_url: String,
    pub archive_sha256: String,
    pub archive_size_bytes: u64,
    pub raw_size_bytes: u64,
    pub members: Vec<GoldenMember>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcquisitionTier {
    Tier1LocalCache,
    Tier2CompanionShared,
    Tier3HttpsMirror,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcquiredLayer {
    pub layer: GoldenLayerKind,
    pub archive_path: PathBuf,
    pub tier_used: AcquisitionTier,
    pub tier2_skipped_v1: bool,
    pub content_fingerprint: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GoldenReleaseStep {
    Recipes,
    Provision,
    Seal,
    Pack,
}

impl GoldenReleaseStep {
    pub fn parse(raw: &str) -> CoreResult<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "recipes" => Ok(Self::Recipes),
            "provision" => Ok(Self::Provision),
            "seal" => Ok(Self::Seal),
            "pack" => Ok(Self::Pack),
            other => Err(CoreError::InvalidInput(format!(
                "unknown golden-release step '{other}' (expected recipes, provision, seal, or pack)"
            ))),
        }
    }
}

#[must_use]
pub fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

#[must_use]
pub fn is_valid_fingerprint_16hex(s: &str) -> bool {
    s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Computes the canonical 16-hex-char content fingerprint over sorted `name\tsize\tsha256` member lines.
#[must_use]
pub fn compute_content_fingerprint(members: &[GoldenMember]) -> String {
    let mut lines: Vec<String> = members
        .iter()
        .map(|m| {
            format!(
                "{}\t{}\t{}",
                m.name,
                m.size_bytes,
                m.sha256.to_ascii_lowercase()
            )
        })
        .collect();
    lines.sort();
    let payload = lines.join("\n");
    let digest = Sha256::digest(payload.as_bytes());
    hex::encode(&digest[..8])
}

/// Verifies a golden layer manifest against v1 architecture (`x86_64`), digest formats,
/// member fingerprint, and size ceilings.
pub fn verify_golden_manifest(manifest: &GoldenLayerManifest) -> CoreResult<()> {
    if manifest.arch != "x86_64" {
        return Err(CoreError::Golden(format!(
            "unsupported v1 golden architecture '{}' (only x86_64 supported in v1)",
            manifest.arch
        )));
    }
    if !is_valid_sha256_hex(&manifest.archive_sha256) {
        return Err(CoreError::Golden(
            "archive_sha256 must be 64 hex chars".into(),
        ));
    }
    if !is_valid_fingerprint_16hex(&manifest.content_fingerprint) {
        return Err(CoreError::Golden(
            "content_fingerprint must be 16 hex chars".into(),
        ));
    }
    if manifest.members.is_empty() {
        return Err(CoreError::Golden("manifest members cannot be empty".into()));
    }
    for m in &manifest.members {
        if !is_valid_sha256_hex(&m.sha256) {
            return Err(CoreError::Golden(format!(
                "member '{}' has invalid 64-hex SHA-256",
                m.name
            )));
        }
    }

    if manifest.layer == GoldenLayerKind::GoldenBase {
        if !(GOLDEN_BASE_MIN_BYTES..=GOLDEN_BASE_MAX_RAW_BYTES).contains(&manifest.raw_size_bytes) {
            return Err(CoreError::Golden(format!(
                "golden-base raw size {} out of 1..=64 GiB bounds",
                manifest.raw_size_bytes
            )));
        }
        if !(GOLDEN_BASE_MIN_BYTES..=GOLDEN_BASE_MAX_ARCHIVE_BYTES)
            .contains(&manifest.archive_size_bytes)
        {
            return Err(CoreError::Golden(format!(
                "golden-base archive size {} out of 1..=16 GiB bounds",
                manifest.archive_size_bytes
            )));
        }
        let has_raw = manifest.members.iter().any(|m| m.name == "raw.img");
        let has_inputs = manifest.members.iter().any(|m| m.name == "inputs.txt");
        if !has_raw || !has_inputs {
            return Err(CoreError::Golden(
                "golden-base manifest must contain exact members 'raw.img' and 'inputs.txt'".into(),
            ));
        }
    }

    let expected_fp = compute_content_fingerprint(&manifest.members);
    if !expected_fp.eq_ignore_ascii_case(&manifest.content_fingerprint) {
        return Err(CoreError::Golden(format!(
            "content fingerprint mismatch: manifest={}, computed={expected_fp}",
            manifest.content_fingerprint
        )));
    }
    Ok(())
}

/// 3-tier golden layer fetcher (Tier 1 cache -> Tier 2 skipped under BotFatherV1 -> Tier 3 HTTPS mirror).
pub struct GoldenAcquisitionService {
    persistence: Arc<PersistenceManager>,
    http_client: Arc<dyn EphemeralHttpClient>,
    telegram: Arc<dyn TelegramTransport>,
}

impl GoldenAcquisitionService {
    #[must_use]
    pub fn new(
        persistence: Arc<PersistenceManager>,
        http_client: Arc<dyn EphemeralHttpClient>,
        telegram: Arc<dyn TelegramTransport>,
    ) -> Self {
        Self {
            persistence,
            http_client,
            telegram,
        }
    }

    #[must_use]
    pub fn cache_path_for(roots: &StorageRoots, manifest: &GoldenLayerManifest) -> PathBuf {
        roots.cache_dir().join(format!(
            "{}-{}.tar.zst",
            manifest.layer.slug(),
            manifest.content_fingerprint.to_ascii_lowercase()
        ))
    }

    pub async fn acquire_layer(
        &self,
        roots: &StorageRoots,
        manifest: &GoldenLayerManifest,
        host_interface_ips: &[std::net::IpAddr],
    ) -> CoreResult<AcquiredLayer> {
        verify_golden_manifest(manifest)?;

        let cache_path = Self::cache_path_for(roots, manifest);

        // Tier 1: Local verified cache hit
        if let Ok(bytes) = tokio::fs::read(&cache_path).await {
            if bytes.len() as u64 == manifest.archive_size_bytes
                && sha256_hex(&bytes).eq_ignore_ascii_case(&manifest.archive_sha256)
            {
                return Ok(AcquiredLayer {
                    layer: manifest.layer,
                    archive_path: cache_path,
                    tier_used: AcquisitionTier::Tier1LocalCache,
                    tier2_skipped_v1: false,
                    content_fingerprint: manifest.content_fingerprint.clone(),
                });
            }
        }

        // Tier 2: Companion client shared assets (skipped seamlessly under v1 BotFather / Grammers / Hybrid)
        let mut tier2_skipped_v1 = false;
        match self.telegram.transport_kind() {
            TelegramTransportKind::BotFatherV1
            | TelegramTransportKind::GrammersV1
            | TelegramTransportKind::HybridBotFatherAndGrammers => {
                // Confirm transport has no companion client assets and skip directly to Tier 3.
                let _ = self
                    .telegram
                    .execute_action(
                        "assets.fetch_golden",
                        serde_json::json!({
                            "layer": manifest.layer.slug(),
                            "fingerprint": manifest.content_fingerprint,
                        }),
                    )
                    .await;
                tier2_skipped_v1 = true;
            }
            TelegramTransportKind::FutureTdlibIpc => {
                match self
                    .telegram
                    .execute_action(
                        "assets.fetch_golden",
                        serde_json::json!({
                            "layer": manifest.layer.slug(),
                            "fingerprint": manifest.content_fingerprint,
                        }),
                    )
                    .await
                {
                    Err(TelegramError::UnsupportedInV1(_)) => {
                        tier2_skipped_v1 = true;
                    }
                    Ok(val) => {
                        if let Some(p) = val.get("path").and_then(|x| x.as_str()) {
                            let candidate = PathBuf::from(p);
                            if let Ok(bytes) = tokio::fs::read(&candidate).await {
                                if bytes.len() as u64 == manifest.archive_size_bytes
                                    && sha256_hex(&bytes)
                                        .eq_ignore_ascii_case(&manifest.archive_sha256)
                                {
                                    self.persistence
                                        .write_bytes_atomic(&cache_path, &bytes)
                                        .await?;
                                    return Ok(AcquiredLayer {
                                        layer: manifest.layer,
                                        archive_path: cache_path,
                                        tier_used: AcquisitionTier::Tier2CompanionShared,
                                        tier2_skipped_v1: false,
                                        content_fingerprint: manifest.content_fingerprint.clone(),
                                    });
                                }
                            }
                        }
                    }
                    Err(_) => {
                        tier2_skipped_v1 = true;
                    }
                }
            }
        }

        // Tier 3: Direct HTTPS mirror fallback with byte-range resume & up to 2 attempts
        let _ = SsrfGuard::validate_url_stage1(&manifest.archive_url, host_interface_ips)?;
        let partial_path = cache_path.with_extension("tar.zst.part");
        let mut collected = tokio::fs::read(&partial_path).await.unwrap_or_default();
        if collected.len() as u64 > manifest.archive_size_bytes {
            collected.clear();
        }

        let mut last_err = None;
        for _attempt in 0..GOLDEN_MAX_ATTEMPTS {
            let mut headers = BTreeMap::new();
            if !collected.is_empty() && (collected.len() as u64) < manifest.archive_size_bytes {
                headers.insert("Range".into(), format!("bytes={}-", collected.len()));
            }
            let req = EphemeralHttpRequest {
                method: HttpMethod::Get,
                url: manifest.archive_url.clone(),
                headers,
                body: Vec::new(),
                timeout_ms: GOLDEN_FETCH_TIMEOUT_MS,
                follow_redirects: true,
                verify_remote_ip_within_ms: Some(3_000),
            };
            let req_started = std::time::Instant::now();
            match self.http_client.send_request(req).await {
                Ok(resp) if resp.status == 200 || resp.status == 206 => {
                    let elapsed_ms = req_started.elapsed().as_millis() as u64;
                    if let Err(e) = SsrfGuard::validate_post_response(
                        resp.resolved_remote_ip,
                        elapsed_ms,
                        host_interface_ips,
                    ) {
                        last_err = Some(e);
                        break;
                    }
                    if resp.status == 200 {
                        collected = resp.body;
                    } else {
                        collected.extend_from_slice(&resp.body);
                    }
                    if collected.len() as u64 == manifest.archive_size_bytes
                        && sha256_hex(&collected).eq_ignore_ascii_case(&manifest.archive_sha256)
                    {
                        let _ = tokio::fs::remove_file(&partial_path).await;
                        self.persistence
                            .write_bytes_atomic(&cache_path, &collected)
                            .await?;
                        return Ok(AcquiredLayer {
                            layer: manifest.layer,
                            archive_path: cache_path,
                            tier_used: AcquisitionTier::Tier3HttpsMirror,
                            tier2_skipped_v1,
                            content_fingerprint: manifest.content_fingerprint.clone(),
                        });
                    }
                    let _ = self
                        .persistence
                        .write_bytes_atomic(&partial_path, &collected)
                        .await;
                    last_err = Some(CoreError::Golden(format!(
                        "downloaded layer size/checksum mismatch (got {} bytes)",
                        collected.len()
                    )));
                }
                Ok(resp) => {
                    last_err = Some(CoreError::Golden(format!(
                        "HTTPS mirror returned HTTP {}",
                        resp.status
                    )));
                }
                Err(e) => {
                    last_err = Some(CoreError::Platform(e));
                }
            }
        }

        Err(last_err.unwrap_or_else(|| CoreError::Golden("golden layer fetch failed".into())))
    }
}

/// Executes a deterministic developer golden-release step into `out_dir`.
pub async fn run_golden_release_step(
    persistence: &PersistenceManager,
    step: GoldenReleaseStep,
    out_dir: &Path,
) -> CoreResult<PathBuf> {
    persistence.ensure_dir_0700(out_dir).await?;
    let marker_file = match step {
        GoldenReleaseStep::Recipes => out_dir.join("recipes.manifest.json"),
        GoldenReleaseStep::Provision => out_dir.join("provisioned.marker"),
        GoldenReleaseStep::Seal => out_dir.join("sealed.marker"),
        GoldenReleaseStep::Pack => out_dir.join("golden-catalog.json"),
    };
    let payload = serde_json::json!({
        "step": step,
        "arch": "x86_64",
        "layers": GoldenLayerKind::ALL.iter().map(|l| l.slug()).collect::<Vec<_>>(),
    });
    persistence.save_json_atomic(&marker_file, &payload).await?;
    Ok(marker_file)
}

#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}
