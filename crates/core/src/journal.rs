use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::Utc;
use tokio::io::AsyncWriteExt;
use tokio::sync::Mutex;

use crate::diagnostics::SecretScrubber;
use crate::error::CoreResult;

pub const ACTIVITY_LOG_MAX_BYTES: u64 = 5 * 1024 * 1024; // 5 MiB

/// Serialized activity journal (`activity.log`) with 5 MiB single-backup rotation (`0600`)
/// and automatic secret scrubbing before persisting.
pub struct ActivityJournal {
    path: PathBuf,
    backup_path: PathBuf,
    max_bytes: u64,
    write_lock: Mutex<()>,
    scrubber: Mutex<Option<Arc<SecretScrubber>>>,
}

impl ActivityJournal {
    #[must_use]
    pub fn new(path: PathBuf, backup_path: PathBuf) -> Self {
        Self {
            path,
            backup_path,
            max_bytes: ACTIVITY_LOG_MAX_BYTES,
            write_lock: Mutex::new(()),
            scrubber: Mutex::new(None),
        }
    }

    #[must_use]
    pub fn with_max_bytes(path: PathBuf, backup_path: PathBuf, max_bytes: u64) -> Self {
        Self {
            path,
            backup_path,
            max_bytes: max_bytes.max(128),
            write_lock: Mutex::new(()),
            scrubber: Mutex::new(None),
        }
    }

    #[must_use]
    pub fn with_scrubber(self, scrubber: Arc<SecretScrubber>) -> Self {
        Self {
            path: self.path,
            backup_path: self.backup_path,
            max_bytes: self.max_bytes,
            write_lock: self.write_lock,
            scrubber: Mutex::new(Some(scrubber)),
        }
    }

    pub async fn set_scrubber(&self, scrubber: Arc<SecretScrubber>) {
        *self.scrubber.lock().await = Some(scrubber);
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[must_use]
    pub fn backup_path(&self) -> &Path {
        &self.backup_path
    }

    pub async fn append_scrubbed(
        &self,
        category: &str,
        message: &str,
        scrubber: &SecretScrubber,
    ) -> CoreResult<()> {
        let scrubbed_vault = scrubber.scrub_str(message).0;
        let scrubbed_patterns = SecretScrubber::scrub_common_secret_patterns(&scrubbed_vault);
        self.append_raw_inner(category, &scrubbed_patterns).await
    }

    pub async fn append(&self, category: &str, message: &str) -> CoreResult<()> {
        let scrubber_opt = self.scrubber.lock().await.clone();
        let after_vault = match scrubber_opt {
            Some(s) => s.scrub_str(message).0,
            None => message.to_string(),
        };
        let after_patterns = SecretScrubber::scrub_common_secret_patterns(&after_vault);
        self.append_raw_inner(category, &after_patterns).await
    }

    async fn append_raw_inner(&self, category: &str, message: &str) -> CoreResult<()> {
        let _guard = self.write_lock.lock().await;
        if let Some(parent) = self.path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }

        let current_len = tokio::fs::metadata(&self.path)
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        if current_len >= self.max_bytes {
            let _ = tokio::fs::remove_file(&self.backup_path).await;
            let _ = tokio::fs::rename(&self.path, &self.backup_path).await;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = tokio::fs::set_permissions(
                    &self.backup_path,
                    std::fs::Permissions::from_mode(0o600),
                )
                .await;
            }
        }

        let ts = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let sanitized_msg = message.replace(['\r', '\n'], " ");
        let line = format!("{ts} [{category}] {sanitized_msg}\n");

        let mut file = tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = file
                .set_permissions(std::fs::Permissions::from_mode(0o600))
                .await;
        }
        file.write_all(line.as_bytes()).await?;
        file.flush().await?;
        Ok(())
    }

    pub async fn flush(&self) -> CoreResult<()> {
        let _guard = self.write_lock.lock().await;
        if tokio::fs::try_exists(&self.path).await.unwrap_or(false) {
            let file = tokio::fs::OpenOptions::new()
                .write(true)
                .open(&self.path)
                .await?;
            file.sync_all().await?;
        }
        Ok(())
    }

    pub async fn tail(
        &self,
        limit: usize,
        filter: Option<&str>,
        failures_only: bool,
    ) -> CoreResult<Vec<String>> {
        let _guard = self.write_lock.lock().await;
        let Ok(content) = tokio::fs::read_to_string(&self.path).await else {
            return Ok(Vec::new());
        };
        let filter_lower = filter.map(str::to_ascii_lowercase);
        let mut lines: Vec<String> = content
            .lines()
            .filter(|line| {
                if failures_only {
                    let lower = line.to_ascii_lowercase();
                    if !lower.contains("error")
                        && !lower.contains("fail")
                        && !lower.contains("tamper")
                        && !lower.contains("panic")
                    {
                        return false;
                    }
                }
                if let Some(f) = &filter_lower {
                    if !line.to_ascii_lowercase().contains(f) {
                        return false;
                    }
                }
                true
            })
            .map(ToString::to_string)
            .collect();
        if lines.len() > limit {
            let start = lines.len() - limit;
            lines.drain(0..start);
        }
        Ok(lines)
    }
}
