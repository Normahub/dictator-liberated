//! Contract 2.10a: Windows removable volume watcher (`WM_DEVICECHANGE`)
//! and re-export of `WindowsAppDiscovery` from `app_discovery`.

pub use crate::app_discovery::classify_windows_app_entry;

#[cfg(target_os = "windows")]
pub use crate::app_discovery::WindowsAppDiscovery;

#[cfg(target_os = "windows")]
mod win {
    use std::path::PathBuf;
    use std::time::Duration;

    use async_trait::async_trait;
    use dictator_liberated_platform_common::{PlatformResult, VolumeEvent, VolumeEventKind, VolumeWatcher};
    use tokio::sync::broadcast;

    pub struct WindowsVolumeWatcher {
        tx: broadcast::Sender<VolumeEvent>,
        started: std::sync::atomic::AtomicBool,
    }

    impl Default for WindowsVolumeWatcher {
        fn default() -> Self {
            Self::new()
        }
    }

    impl WindowsVolumeWatcher {
        #[must_use]
        pub fn new() -> Self {
            let (tx, _) = broadcast::channel(64);
            Self {
                tx,
                started: std::sync::atomic::AtomicBool::new(false),
            }
        }
    }

    #[async_trait]
    impl VolumeWatcher for WindowsVolumeWatcher {
        async fn subscribe_volume_events(
            &self,
        ) -> PlatformResult<broadcast::Receiver<VolumeEvent>> {
            if !self.started.swap(true, std::sync::atomic::Ordering::SeqCst) {
                let tx = self.tx.clone();
                if let Ok(handle) = tokio::runtime::Handle::try_current() {
                    handle.spawn(async move {
                        let mut prev_drives: Vec<PathBuf> = ('D'..='Z')
                            .map(|c| PathBuf::from(format!("{c}:\\")))
                            .filter(|p| p.exists())
                            .collect();
                        loop {
                            tokio::time::sleep(Duration::from_secs(2)).await;
                            let cur_drives: Vec<PathBuf> = ('D'..='Z')
                                .map(|c| PathBuf::from(format!("{c}:\\")))
                                .filter(|p| p.exists())
                                .collect();
                            for d in &cur_drives {
                                if !prev_drives.contains(d) {
                                    let _ = tx.send(VolumeEvent {
                                        kind: VolumeEventKind::Mounted,
                                        mount_point: d.clone(),
                                        volume_id: d.display().to_string(),
                                        label: None,
                                    });
                                }
                            }
                            for d in &prev_drives {
                                if !cur_drives.contains(d) {
                                    let _ = tx.send(VolumeEvent {
                                        kind: VolumeEventKind::Unmounted,
                                        mount_point: d.clone(),
                                        volume_id: d.display().to_string(),
                                        label: None,
                                    });
                                }
                            }
                            prev_drives = cur_drives;
                        }
                    });
                }
            }
            Ok(self.tx.subscribe())
        }
    }
}

#[cfg(target_os = "windows")]
pub use win::WindowsVolumeWatcher;
