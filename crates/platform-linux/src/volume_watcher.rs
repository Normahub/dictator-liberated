//! Contract 2.10a: Linux removable volume watcher (UDisks2 D-Bus / `/proc/mounts` diff)
//! and re-export of `LinuxAppDiscovery` from `app_discovery`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use dictator_liberated_platform_common::{PlatformResult, VolumeEvent, VolumeEventKind, VolumeWatcher};
use tokio::sync::broadcast;
use zbus::Connection;

pub use crate::app_discovery::LinuxAppDiscovery;

pub struct LinuxVolumeWatcher {
    tx: broadcast::Sender<VolumeEvent>,
    started: Arc<std::sync::atomic::AtomicBool>,
}

impl Default for LinuxVolumeWatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl LinuxVolumeWatcher {
    #[must_use]
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(64);
        Self {
            tx,
            started: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }

    fn parse_removable_mounts(mounts: &str) -> BTreeMap<String, PathBuf> {
        let mut map = BTreeMap::new();
        for line in mounts.lines() {
            let mut cols = line.split_whitespace();
            let Some(dev) = cols.next() else {
                continue;
            };
            let Some(mp_raw) = cols.next() else {
                continue;
            };
            let mp = PathBuf::from(mp_raw.replace("\\040", " "));
            let mp_str = mp.to_string_lossy();
            if mp_str.starts_with("/media/")
                || mp_str.starts_with("/run/media/")
                || mp_str.starts_with("/mnt/")
            {
                map.insert(dev.to_string(), mp);
            }
        }
        map
    }

    fn ensure_monitor_started(&self) {
        if self.started.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let tx = self.tx.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                // Verify UDisks2 availability for diagnostics; also poll /proc/mounts diff reliably.
                let _udisks_ok = Connection::system().await.is_ok();
                let mut prev = tokio::fs::read_to_string("/proc/mounts")
                    .await
                    .map(|m| Self::parse_removable_mounts(&m))
                    .unwrap_or_default();

                loop {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    let Ok(mounts_txt) = tokio::fs::read_to_string("/proc/mounts").await else {
                        continue;
                    };
                    let cur = Self::parse_removable_mounts(&mounts_txt);

                    for (dev, mp) in &cur {
                        if !prev.contains_key(dev) {
                            let label = mp
                                .file_name()
                                .and_then(|n| n.to_str())
                                .map(ToString::to_string);
                            let _ = tx.send(VolumeEvent {
                                kind: VolumeEventKind::Mounted,
                                mount_point: mp.clone(),
                                volume_id: dev.clone(),
                                label,
                            });
                        }
                    }
                    for (dev, mp) in &prev {
                        if !cur.contains_key(dev) {
                            let label = mp
                                .file_name()
                                .and_then(|n| n.to_str())
                                .map(ToString::to_string);
                            let _ = tx.send(VolumeEvent {
                                kind: VolumeEventKind::Unmounted,
                                mount_point: mp.clone(),
                                volume_id: dev.clone(),
                                label,
                            });
                        }
                    }
                    prev = cur;
                }
            });
        }
    }
}

#[async_trait]
impl VolumeWatcher for LinuxVolumeWatcher {
    async fn subscribe_volume_events(&self) -> PlatformResult<broadcast::Receiver<VolumeEvent>> {
        self.ensure_monitor_started();
        Ok(self.tx.subscribe())
    }
}
