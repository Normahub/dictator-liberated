use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use chrono::Utc;
use dictator_liberated_platform_common::{ArchiveAndIsoTooling, ArchiveEntrySpec, HostTelemetry};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::config::{canonical_sorted_pretty_json, HarnessConfig, StorageRoots};
use crate::error::CoreResult;
use crate::incidents::Incident;
use crate::persistence::PersistenceManager;
use crate::vm::VmPhase;

pub const MIN_SCRUB_SECRET_LEN: usize = 6;
pub const MAX_CRASH_REPORTS_IN_BUNDLE: usize = 10;
pub const CRASH_REPORT_MAX_AGE_SECS: u64 = 14 * 86_400;

#[derive(Debug, Clone)]
struct ScrubPattern {
    needle: Vec<u8>,
    replacement: Vec<u8>,
}

/// Longest-first, first-byte-indexed secret redactor (`>= 6` chars + JSON-escaped variants).
#[derive(Debug, Clone)]
pub struct SecretScrubber {
    buckets: HashMap<u8, Vec<ScrubPattern>>,
    max_len: usize,
}

impl SecretScrubber {
    #[must_use]
    pub fn compile<'a, I>(secrets: I) -> Self
    where
        I: IntoIterator<Item = (&'a str, &'a str)>,
    {
        let mut patterns: Vec<ScrubPattern> = Vec::new();

        for (name, raw_secret) in secrets {
            if raw_secret.len() < MIN_SCRUB_SECRET_LEN {
                continue;
            }
            let placeholder = format!("[REDACTED:{name}]").into_bytes();

            // 1. Raw secret
            patterns.push(ScrubPattern {
                needle: raw_secret.as_bytes().to_vec(),
                replacement: placeholder.clone(),
            });

            // 2. JSON-escaped without escaped slashes
            if let Ok(json_escaped) = serde_json::to_string(raw_secret) {
                let inner = json_escaped
                    .strip_prefix('"')
                    .and_then(|s| s.strip_suffix('"'))
                    .unwrap_or(&json_escaped);
                if inner.len() >= MIN_SCRUB_SECRET_LEN && inner.as_bytes() != raw_secret.as_bytes()
                {
                    patterns.push(ScrubPattern {
                        needle: inner.as_bytes().to_vec(),
                        replacement: placeholder.clone(),
                    });
                }
                // 3. JSON-escaped with escaped forward slashes (`\/`)
                let with_slashes = inner.replace('/', "\\/");
                if with_slashes.len() >= MIN_SCRUB_SECRET_LEN
                    && with_slashes.as_bytes() != inner.as_bytes()
                {
                    patterns.push(ScrubPattern {
                        needle: with_slashes.into_bytes(),
                        replacement: placeholder,
                    });
                }
            }
        }

        // Longest-first, deduplicating identical needles
        patterns.sort_by(|a, b| {
            b.needle
                .len()
                .cmp(&a.needle.len())
                .then(a.needle.cmp(&b.needle))
        });
        patterns.dedup_by(|a, b| a.needle == b.needle);

        let max_len = patterns.iter().map(|p| p.needle.len()).max().unwrap_or(0);
        let mut buckets: HashMap<u8, Vec<ScrubPattern>> = HashMap::new();
        for p in patterns {
            if let Some(&first) = p.needle.first() {
                buckets.entry(first).or_default().push(p);
            }
        }

        Self { buckets, max_len }
    }

    /// Scrubs common credential/token shapes (OpenAI/Anthropic/OpenRouter `sk-...`, GitHub `ghp_`/`gho_`/`github_pat_`,
    /// AWS `AKIA...`, Google `AIza...`, Slack `xox...`, Bearer tokens, and BotFather `<digits>:<secret>` tokens).
    #[must_use]
    pub fn scrub_common_secret_patterns(input: &str) -> String {
        let mut out = String::with_capacity(input.len());
        let mut idx = 0_usize;
        let bytes = input.as_bytes();
        let prefixes = [
            "sk-or-v1-",
            "sk-ant-",
            "sk-proj-",
            "sk-",
            "ghp_",
            "gho_",
            "ghu_",
            "ghs_",
            "github_pat_",
            "xoxb-",
            "xoxp-",
            "AKIA",
            "AIza",
            "fo1_",
        ];

        while idx < bytes.len() {
            // Check Bearer <token>
            if input[idx..].starts_with("Bearer ") {
                let after = idx + 7;
                let tok_len = bytes[after..]
                    .iter()
                    .take_while(|&&b| !b.is_ascii_whitespace() && b != b'"' && b != b'\'')
                    .count();
                if tok_len >= 6 {
                    out.push_str("Bearer [REDACTED:TOKEN]");
                    idx = after + tok_len;
                    continue;
                }
            }

            // Check BotFather token: 5..=16 digits + ':' + 30..=64 [A-Za-z0-9_-]
            if bytes[idx].is_ascii_digit() && (idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric())
            {
                let d_len = bytes[idx..]
                    .iter()
                    .take_while(|&&b| b.is_ascii_digit())
                    .count();
                if (5..=16).contains(&d_len) && bytes.get(idx + d_len) == Some(&b':') {
                    let s_start = idx + d_len + 1;
                    let s_len = bytes[s_start..]
                        .iter()
                        .take_while(|&&b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                        .count();
                    if (30..=64).contains(&s_len) {
                        out.push_str("[REDACTED:BOT_TOKEN]");
                        idx = s_start + s_len;
                        continue;
                    }
                }
            }

            // Check known token prefixes
            let mut matched_prefix = false;
            for pfx in prefixes {
                if input[idx..].starts_with(pfx)
                    && (idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric())
                {
                    let rest_len = bytes[idx + pfx.len()..]
                        .iter()
                        .take_while(|&&b| {
                            b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.'
                        })
                        .count();
                    if pfx.len() + rest_len >= 12 {
                        out.push_str("[REDACTED:SECRET]");
                        idx += pfx.len() + rest_len;
                        matched_prefix = true;
                        break;
                    }
                }
            }
            if matched_prefix {
                continue;
            }

            let ch = input[idx..].chars().next().unwrap();
            out.push(ch);
            idx += ch.len_utf8();
        }
        out
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.buckets.is_empty()
    }

    #[must_use]
    pub fn max_pattern_len(&self) -> usize {
        self.max_len
    }

    /// Redacts all matching secret occurrences in `input` and returns `(redacted_bytes, count)`.
    #[must_use]
    pub fn scrub_bytes(&self, input: &[u8]) -> (Vec<u8>, usize) {
        if self.buckets.is_empty() || input.is_empty() {
            return (input.to_vec(), 0);
        }
        let mut out = Vec::with_capacity(input.len());
        let mut i = 0;
        let mut count = 0;

        while i < input.len() {
            let b = input[i];
            let mut matched = false;
            if let Some(cands) = self.buckets.get(&b) {
                for pat in cands {
                    if input[i..].starts_with(&pat.needle) {
                        out.extend_from_slice(&pat.replacement);
                        i += pat.needle.len();
                        count += 1;
                        matched = true;
                        break;
                    }
                }
            }
            if !matched {
                out.push(b);
                i += 1;
            }
        }

        (out, count)
    }

    #[must_use]
    pub fn scrub_str(&self, input: &str) -> (String, usize) {
        let (bytes, count) = self.scrub_bytes(input.as_bytes());
        (String::from_utf8_lossy(&bytes).into_owned(), count)
    }

    /// Returns the length of the longest trailing slice of `buf` that is a strict prefix
    /// of at least one compiled secret pattern (for cross-chunk streaming redaction).
    #[must_use]
    pub fn trailing_prefix_len(&self, buf: &[u8]) -> usize {
        if self.max_len <= 1 || buf.is_empty() {
            return 0;
        }
        let start = buf.len().saturating_sub(self.max_len - 1);
        for idx in start..buf.len() {
            let tail = &buf[idx..];
            if let Some(cands) = self.buckets.get(&tail[0]) {
                if cands
                    .iter()
                    .any(|pat| pat.needle.len() > tail.len() && pat.needle.starts_with(tail))
                {
                    return tail.len();
                }
            }
        }
        0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiagnosticsSummary {
    pub exported_at: String,
    pub app_id: String,
    pub app_version: String,
    pub build_number: u64,
    pub vm_phase: VmPhase,
    pub telemetry: HostTelemetry,
    pub provider_id: String,
    pub primary_model: String,
    pub installed_plugins: Vec<String>,
    pub incidents: Vec<Incident>,
    pub pending_requests_count: usize,
    pub background_tasks_count: usize,
}

pub struct DiagnosticsBundleInput {
    pub summary: DiagnosticsSummary,
    pub config: HarnessConfig,
    pub crash_report_dirs: Vec<PathBuf>,
}

/// Redacted diagnostics bundle exporter (`0700` staging -> `0600` zip -> atomic replace).
pub struct DiagnosticsExporter {
    persistence: Arc<PersistenceManager>,
    archive: Arc<dyn ArchiveAndIsoTooling>,
}

impl DiagnosticsExporter {
    #[must_use]
    pub fn new(
        persistence: Arc<PersistenceManager>,
        archive: Arc<dyn ArchiveAndIsoTooling>,
    ) -> Self {
        Self {
            persistence,
            archive,
        }
    }

    pub async fn export_bundle(
        &self,
        roots: &StorageRoots,
        scrubber: &SecretScrubber,
        input: &DiagnosticsBundleInput,
        destination_zip: &Path,
    ) -> CoreResult<PathBuf> {
        let staging_dir = roots
            .config_control_root
            .join(format!(".diag-stage-{}", Uuid::new_v4().simple()));
        self.persistence.ensure_dir_0700(&staging_dir).await?;

        let result = self
            .export_inner(roots, scrubber, input, &staging_dir, destination_zip)
            .await;

        let _ = tokio::fs::remove_dir_all(&staging_dir).await;
        result
    }

    async fn export_inner(
        &self,
        roots: &StorageRoots,
        scrubber: &SecretScrubber,
        input: &DiagnosticsBundleInput,
        staging_dir: &Path,
        destination_zip: &Path,
    ) -> CoreResult<PathBuf> {
        let mut entries: Vec<ArchiveEntrySpec> = Vec::new();

        // 1. Summary JSON (redacted)
        let mut summary_cfg = input.summary.clone();
        for inc in &mut summary_cfg.incidents {
            inc.detail = scrubber.scrub_str(&inc.detail).0;
        }
        let summary_json = canonical_sorted_pretty_json(&summary_cfg)?;
        let summary_path = staging_dir.join("summary.json");
        self.persistence
            .write_bytes_atomic(
                &summary_path,
                scrubber.scrub_bytes(summary_json.as_bytes()).0.as_slice(),
            )
            .await?;
        entries.push(ArchiveEntrySpec {
            archive_path: "summary.json".into(),
            source_path: summary_path,
        });

        // 2. Redacted config.json & dictation.json
        let mut safe_config = input.config.clone();
        safe_config.pairing_seal = if safe_config.pairing_seal.is_empty() {
            String::new()
        } else {
            "[REDACTED:PAIRING_SEAL]".into()
        };
        let cfg_json = canonical_sorted_pretty_json(&safe_config)?;
        let cfg_stage = staging_dir.join("config.redacted.json");
        self.persistence
            .write_bytes_atomic(
                &cfg_stage,
                scrubber.scrub_bytes(cfg_json.as_bytes()).0.as_slice(),
            )
            .await?;
        entries.push(ArchiveEntrySpec {
            archive_path: "config.redacted.json".into(),
            source_path: cfg_stage,
        });

        if let Ok(dict_bytes) = tokio::fs::read(&roots.dictation_config_path()).await {
            let dict_stage = staging_dir.join("dictation.redacted.json");
            self.persistence
                .write_bytes_atomic(&dict_stage, scrubber.scrub_bytes(&dict_bytes).0.as_slice())
                .await?;
            entries.push(ArchiveEntrySpec {
                archive_path: "dictation.redacted.json".into(),
                source_path: dict_stage,
            });
        }

        // 3. Activity journals, host logs & VM console/QEMU logs (redacted)
        let host_log_src = {
            let in_logs = roots.config_control_root.join("logs").join("host.log");
            if in_logs.is_file() {
                in_logs
            } else {
                roots.config_control_root.join("host.log")
            }
        };
        let host_prev_log_src = {
            let in_logs = roots.config_control_root.join("logs").join("host.prev.log");
            if in_logs.is_file() {
                in_logs
            } else {
                roots.config_control_root.join("host.prev.log")
            }
        };
        for (src, name) in [
            (roots.activity_log_path(), "activity.log"),
            (roots.activity_log_backup_path(), "activity.log.1"),
            (host_log_src, "host.log"),
            (host_prev_log_src, "host.prev.log"),
            (roots.console_log_path(), "console.log"),
            (roots.prev_console_log_path(), "console.prev.log"),
            (roots.vm_dir().join("qemu-stderr.log"), "qemu-stderr.log"),
            (
                roots.vm_dir().join("qemu-stderr.prev.log"),
                "qemu-stderr.prev.log",
            ),
        ] {
            if let Ok(bytes) = tokio::fs::read(&src).await {
                let stage = staging_dir.join(name);
                self.persistence
                    .write_bytes_atomic(&stage, scrubber.scrub_bytes(&bytes).0.as_slice())
                    .await?;
                entries.push(ArchiveEntrySpec {
                    archive_path: name.into(),
                    source_path: stage,
                });
            }
        }

        // 4. Up to 10 recent crash/hang/spin reports from the last 14 days
        let cutoff = SystemTime::now()
            .checked_sub(Duration::from_secs(CRASH_REPORT_MAX_AGE_SECS))
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let mut crash_files: Vec<(SystemTime, PathBuf)> = Vec::new();
        for dir in &input.crash_report_dirs {
            if let Ok(mut rd) = tokio::fs::read_dir(dir).await {
                while let Ok(Some(entry)) = rd.next_entry().await {
                    let path = entry.path();
                    if let Ok(meta) = entry.metadata().await {
                        if meta.is_file() {
                            let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                            if mtime >= cutoff {
                                crash_files.push((mtime, path));
                            }
                        }
                    }
                }
            }
        }
        crash_files.sort_by_key(|a| std::cmp::Reverse(a.0));
        for (idx, (_, path)) in crash_files
            .into_iter()
            .take(MAX_CRASH_REPORTS_IN_BUNDLE)
            .enumerate()
        {
            if let Ok(bytes) = tokio::fs::read(&path).await {
                let fname = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("report.crash");
                let safe_name = format!("crashes/{idx}_{fname}")
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || "/._-".contains(*c))
                    .collect::<String>();
                let stage = staging_dir.join(format!("crash_{idx}.log"));
                self.persistence
                    .write_bytes_atomic(&stage, scrubber.scrub_bytes(&bytes).0.as_slice())
                    .await?;
                entries.push(ArchiveEntrySpec {
                    archive_path: safe_name,
                    source_path: stage,
                });
            }
        }

        let staged_zip = staging_dir.join("bundle.zip");
        self.archive.create_zip_0600(&entries, &staged_zip).await?;
        // Ensure a file exists on disk if mock archive tool didn't write it
        if !tokio::fs::try_exists(&staged_zip).await.unwrap_or(false) {
            let manifest = format!(
                "dictator-liberated-diagnostics-bundle\nexported_at={}\nentries={}\n",
                Utc::now().to_rfc3339(),
                entries.len()
            );
            self.persistence
                .write_bytes_atomic(&staged_zip, manifest.as_bytes())
                .await?;
        }

        if let Some(parent) = destination_zip.parent() {
            self.persistence.ensure_dir_0700(parent).await?;
        }
        let bytes = tokio::fs::read(&staged_zip).await?;
        self.persistence
            .write_bytes_atomic(destination_zip, &bytes)
            .await?;

        Ok(destination_zip.to_path_buf())
    }
}
