//! Contract 2.3: Linux `SO_PEERCRED` + `/proc/<pid>/exe` peer trust & Ed25519/DSA package verification.

use std::collections::VecDeque;
use std::io;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use async_trait::async_trait;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use dictator_liberated_platform_common::{
    PackageVerifier, PeerCredential, PeerTrustVerifier, PeerVerdict, PlatformError, PlatformResult,
    VerifiedPackageMetadata,
};

const MAX_CACHE_ENTRIES: usize = 64;

/// Extracts kernel-verified peer credentials from a connected Unix domain socket using `SO_PEERCRED`.
pub fn extract_unix_peer_credential(fd: &impl AsRawFd) -> PlatformResult<PeerCredential> {
    let mut ucred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: `ucred` and `len` are valid stack-allocated output buffers.
    let rc = unsafe {
        libc::getsockopt(
            fd.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut ucred).cast(),
            &raw mut len,
        )
    };
    if rc < 0 {
        return Err(PlatformError::Io(io::Error::last_os_error()));
    }
    let pid = u32::try_from(ucred.pid).unwrap_or(0);
    let exe_path = std::fs::read_link(format!("/proc/{pid}/exe")).ok();
    Ok(PeerCredential {
        pid,
        uid: Some(ucred.uid),
        gid: Some(ucred.gid),
        exe_path,
        token_bytes: Vec::new(),
    })
}

fn current_euid() -> u32 {
    // SAFETY: `geteuid` is always safe and side-effect free.
    unsafe { libc::geteuid() }
}

fn proc_tracer_pid(pid: u32) -> Option<u32> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("TracerPid:") {
            return rest.trim().parse::<u32>().ok();
        }
    }
    None
}

/// Linux peer-trust verifier with bounded 64-entry LRU cache.
pub struct LinuxPeerTrustVerifier {
    cache: Mutex<VecDeque<(PeerCredential, PeerVerdict)>>,
    self_exe: Option<PathBuf>,
    self_uid: u32,
}

impl Default for LinuxPeerTrustVerifier {
    fn default() -> Self {
        Self::new()
    }
}

impl LinuxPeerTrustVerifier {
    #[must_use]
    pub fn new() -> Self {
        Self {
            cache: Mutex::new(VecDeque::with_capacity(MAX_CACHE_ENTRIES)),
            self_exe: std::env::current_exe()
                .ok()
                .and_then(|p| p.canonicalize().ok()),
            self_uid: current_euid(),
        }
    }

    #[must_use]
    pub fn cached_len(&self) -> usize {
        self.cache.lock().map(|c| c.len()).unwrap_or(0)
    }

    fn evaluate_uncached(&self, cred: &PeerCredential) -> PeerVerdict {
        if cred.pid == 0 {
            return PeerVerdict::Stranger;
        }
        if let Some(uid) = cred.uid {
            if uid != self.self_uid {
                return PeerVerdict::Stranger;
            }
        } else {
            return PeerVerdict::Stranger;
        }

        if let Some(tracer) = proc_tracer_pid(cred.pid) {
            if tracer != 0 {
                return PeerVerdict::Unhardened;
            }
        }

        let resolved_exe = std::fs::read_link(format!("/proc/{}/exe", cred.pid))
            .ok()
            .or_else(|| cred.exe_path.clone())
            .and_then(|p| p.canonicalize().ok().or(Some(p)));

        let Some(exe) = resolved_exe else {
            return PeerVerdict::Stranger;
        };

        if let Ok(meta) = std::fs::metadata(&exe) {
            use std::os::unix::fs::MetadataExt;
            let untrusted_owner = meta.uid() != self.self_uid && meta.uid() != 0;
            let is_self_exe = self.self_exe.as_ref().is_some_and(|s| s == &exe);
            let writable_peer_bin = !is_self_exe && (meta.mode() & 0o022) != 0;
            if untrusted_owner || writable_peer_bin {
                return PeerVerdict::Unhardened;
            }
        }

        let file_name = exe.file_name().and_then(|n| n.to_str()).unwrap_or_default();

        if let Some(self_exe) = &self.self_exe {
            if &exe == self_exe {
                return PeerVerdict::Trusted;
            }
            if let (Some(self_dir), Some(peer_dir)) = (self_exe.parent(), exe.parent()) {
                if self_dir == peer_dir {
                    if file_name.starts_with("dictator-liberated-setup-helper") {
                        return PeerVerdict::Setup;
                    }
                    if file_name.starts_with("dictator-liberated-") {
                        return PeerVerdict::Trusted;
                    }
                }
            }
        }

        if cred.pid == std::process::id() {
            return PeerVerdict::Trusted;
        }
        PeerVerdict::Stranger
    }
}

#[async_trait]
impl PeerTrustVerifier for LinuxPeerTrustVerifier {
    async fn verify_ipc_peer(&self, cred: &PeerCredential) -> PlatformResult<PeerVerdict> {
        {
            let mut cache = self
                .cache
                .lock()
                .map_err(|_| PlatformError::Other("peer trust cache mutex poisoned".into()))?;
            if let Some(pos) = cache.iter().position(|(c, _)| c == cred) {
                let (key, verdict) = cache.remove(pos).expect("valid cache index");
                cache.push_back((key, verdict));
                return Ok(verdict);
            }
        }

        let verdict = self.evaluate_uncached(cred);

        let mut cache = self
            .cache
            .lock()
            .map_err(|_| PlatformError::Other("peer trust cache mutex poisoned".into()))?;
        if let Some(pos) = cache.iter().position(|(c, _)| c == cred) {
            cache.remove(pos);
        } else if cache.len() >= MAX_CACHE_ENTRIES {
            cache.pop_front();
        }
        cache.push_back((cred.clone(), verdict));
        Ok(verdict)
    }
}

/// Linux update archive verifier using `ed25519-dalek` and metadata inspection.
#[derive(Debug, Default, Clone)]
pub struct LinuxPackageVerifier;

impl LinuxPackageVerifier {
    fn verify_ed25519_detached(
        archive_bytes: &[u8],
        sig_bytes: &[u8],
        ed25519_pub: &[u8],
    ) -> PlatformResult<()> {
        let key_bytes: [u8; 32] = ed25519_pub.try_into().map_err(|_| {
            PlatformError::VerifyFailed("Ed25519 public key must be 32 raw bytes".into())
        })?;
        let verifying_key = VerifyingKey::from_bytes(&key_bytes)
            .map_err(|e| PlatformError::VerifyFailed(format!("invalid Ed25519 key: {e}")))?;
        let sig_arr: [u8; 64] = sig_bytes.try_into().map_err(|_| {
            PlatformError::VerifyFailed("Ed25519 signature must be 64 bytes".into())
        })?;
        let signature = Signature::from_bytes(&sig_arr);
        verifying_key
            .verify(archive_bytes, &signature)
            .map_err(|e| PlatformError::VerifyFailed(format!("Ed25519 verification failed: {e}")))
    }

    fn verify_dsa_with_openssl(
        archive_path: &Path,
        dsa_sig_path: &Path,
        dsa_pub: &[u8],
    ) -> PlatformResult<()> {
        let tmp_pub = std::env::temp_dir().join(format!(
            "dictator-liberated-dsa-pub-{}-{}.pem",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::write(&tmp_pub, dsa_pub)?;
        let out = std::process::Command::new("openssl")
            .args(["dgst", "-sha1", "-verify"])
            .arg(&tmp_pub)
            .arg("-signature")
            .arg(dsa_sig_path)
            .arg(archive_path)
            .output();
        let _ = std::fs::remove_file(&tmp_pub);
        match out {
            Ok(o) if o.status.success() => Ok(()),
            Ok(o) => Err(PlatformError::VerifyFailed(format!(
                "DSA-SHA1 verification failed: {}",
                String::from_utf8_lossy(&o.stderr).trim()
            ))),
            Err(e) => Err(PlatformError::VerifyFailed(format!(
                "failed to invoke openssl for DSA verification: {e}"
            ))),
        }
    }

    fn parse_metadata_json(bytes: &[u8]) -> PlatformResult<VerifiedPackageMetadata> {
        let val: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| {
            PlatformError::VerifyFailed(format!("invalid package metadata JSON: {e}"))
        })?;
        let app_id = val
            .get("app_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                PlatformError::VerifyFailed("missing app_id in package metadata".into())
            })?
            .to_string();
        let build_number = val
            .get("build_number")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| {
                PlatformError::VerifyFailed("missing build_number in package metadata".into())
            })?;
        let version = val
            .get("version")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                PlatformError::VerifyFailed("missing version in package metadata".into())
            })?
            .to_string();
        Ok(VerifiedPackageMetadata {
            app_id,
            build_number,
            version,
        })
    }
}

#[async_trait]
impl PackageVerifier for LinuxPackageVerifier {
    async fn verify_archive_signatures(
        &self,
        archive_path: &Path,
        dsa_pub: &[u8],
        ed25519_pub: &[u8],
    ) -> PlatformResult<VerifiedPackageMetadata> {
        if dsa_pub.is_empty() || ed25519_pub.is_empty() {
            return Err(PlatformError::VerifyFailed(
                "both DSA and Ed25519 public keys are required".into(),
            ));
        }
        let archive_bytes = tokio::fs::read(archive_path).await?;
        let ed_sig_path = archive_path.with_extension(format!(
            "{}.ed25519.sig",
            archive_path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("pkg")
        ));
        let alt_ed_sig_path = PathBuf::from(format!("{}.ed25519.sig", archive_path.display()));
        let resolved_ed_sig = if ed_sig_path.exists() {
            ed_sig_path
        } else if alt_ed_sig_path.exists() {
            alt_ed_sig_path
        } else {
            return Err(PlatformError::VerifyFailed(
                "missing detached Ed25519 signature file for archive".into(),
            ));
        };
        let sig_bytes = tokio::fs::read(&resolved_ed_sig).await?;
        Self::verify_ed25519_detached(&archive_bytes, &sig_bytes, ed25519_pub)?;

        let dsa_sig_path = PathBuf::from(format!("{}.dsa.sig", archive_path.display()));
        if !dsa_sig_path.exists() {
            return Err(PlatformError::VerifyFailed(
                "missing detached DSA-SHA1 signature file for archive".into(),
            ));
        }
        Self::verify_dsa_with_openssl(archive_path, &dsa_sig_path, dsa_pub)?;

        let meta_path = PathBuf::from(format!("{}.manifest.json", archive_path.display()));
        if !meta_path.exists() {
            return Err(PlatformError::VerifyFailed(
                "missing package metadata manifest JSON for archive".into(),
            ));
        }
        let meta_bytes = tokio::fs::read(&meta_path).await?;
        Self::parse_metadata_json(&meta_bytes)
    }

    async fn inspect_unpacked_package(
        &self,
        unpacked_dir: &Path,
    ) -> PlatformResult<VerifiedPackageMetadata> {
        for candidate in ["dictator-liberated-package.json", "manifest.json"] {
            let path = unpacked_dir.join(candidate);
            if path.is_file() {
                let bytes = tokio::fs::read(&path).await?;
                return Self::parse_metadata_json(&bytes);
            }
        }
        Err(PlatformError::NotFound(format!(
            "no dictator-liberated-package.json or manifest.json found in {}",
            unpacked_dir.display()
        )))
    }
}
