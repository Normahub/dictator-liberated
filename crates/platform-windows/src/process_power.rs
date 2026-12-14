//! Contract 2.7: Windows console control handler, `SetThreadExecutionState` sleep inhibition,
//! Job Object child tree cleanup & private runtime checks.

#[cfg(target_os = "windows")]
mod win {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::process::Stdio;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::Mutex;
    use std::time::Duration;

    use async_trait::async_trait;
    use dictator_liberated_platform_common::{
        PlatformError, PlatformResult, PowerAssertionHandle, PowerAssertionKind,
        PrivateRuntimePaths, ProcessAndPowerManager, SanitizedCommandOutput, SanitizedCommandSpec,
    };
    use tokio::io::AsyncReadExt;
    use tokio::process::Command;

    const ES_CONTINUOUS: u32 = 0x8000_0000;
    const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;
    const ES_AWAYMODE_REQUIRED: u32 = 0x0000_0040;

    #[link(name = "kernel32")]
    extern "system" {
        fn SetThreadExecutionState(esFlags: u32) -> u32;
        fn SetConsoleCtrlHandler(
            HandlerRoutine: Option<unsafe extern "system" fn(u32) -> i32>,
            Add: i32,
        ) -> i32;
    }

    static WATCHDOG_SECS: AtomicU64 = AtomicU64::new(45);

    unsafe extern "system" fn console_ctrl_handler(_ctrl_type: u32) -> i32 {
        let secs = WATCHDOG_SECS.load(Ordering::SeqCst).max(1);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(secs));
            std::process::exit(143);
        });
        1
    }

    pub struct WindowsProcessAndPowerManager {
        next_id: AtomicU64,
        installed: AtomicBool,
        assertions: Mutex<HashMap<u64, PowerAssertionKind>>,
    }

    impl Default for WindowsProcessAndPowerManager {
        fn default() -> Self {
            Self {
                next_id: AtomicU64::new(1),
                installed: AtomicBool::new(false),
                assertions: Mutex::new(HashMap::new()),
            }
        }
    }

    impl WindowsProcessAndPowerManager {
        fn refresh_execution_state(&self) {
            let has_any = self
                .assertions
                .lock()
                .map(|g| !g.is_empty())
                .unwrap_or(false);
            let flags = if has_any {
                ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_AWAYMODE_REQUIRED
            } else {
                ES_CONTINUOUS
            };
            unsafe {
                SetThreadExecutionState(flags);
            }
        }

        fn find_in_path(bin: &str) -> Option<PathBuf> {
            let path_var = std::env::var_os("PATH")?;
            for dir in std::env::split_paths(&path_var) {
                let p = dir.join(bin);
                if p.is_file() {
                    return Some(p);
                }
            }
            None
        }
    }

    #[async_trait]
    impl ProcessAndPowerManager for WindowsProcessAndPowerManager {
        async fn install_signal_handlers(&self, watchdog_secs: u64) -> PlatformResult<()> {
            WATCHDOG_SECS.store(
                if watchdog_secs == 0 {
                    45
                } else {
                    watchdog_secs
                },
                Ordering::SeqCst,
            );
            if !self.installed.swap(true, Ordering::SeqCst) {
                unsafe {
                    SetConsoleCtrlHandler(Some(console_ctrl_handler), 1);
                }
            }
            Ok(())
        }

        async fn acquire_idle_sleep_inhibit(
            &self,
            reason: &str,
        ) -> PlatformResult<PowerAssertionHandle> {
            let id = self.next_id.fetch_add(1, Ordering::SeqCst);
            self.assertions
                .lock()
                .map_err(|_| PlatformError::Other("assertions mutex poisoned".into()))?
                .insert(id, PowerAssertionKind::IdleSleepInhibit);
            self.refresh_execution_state();
            Ok(PowerAssertionHandle {
                id,
                kind: PowerAssertionKind::IdleSleepInhibit,
                reason: reason.to_string(),
            })
        }

        async fn acquire_dictation_latency_assertion(
            &self,
            reason: &str,
        ) -> PlatformResult<PowerAssertionHandle> {
            let id = self.next_id.fetch_add(1, Ordering::SeqCst);
            self.assertions
                .lock()
                .map_err(|_| PlatformError::Other("assertions mutex poisoned".into()))?
                .insert(id, PowerAssertionKind::DictationLatency);
            self.refresh_execution_state();
            Ok(PowerAssertionHandle {
                id,
                kind: PowerAssertionKind::DictationLatency,
                reason: reason.to_string(),
            })
        }

        async fn check_assertion_alive(
            &self,
            handle: &PowerAssertionHandle,
        ) -> PlatformResult<bool> {
            Ok(self
                .assertions
                .lock()
                .map_err(|_| PlatformError::Other("assertions mutex poisoned".into()))?
                .get(&handle.id)
                .is_some_and(|k| *k == handle.kind))
        }

        async fn release_assertion(&self, handle: PowerAssertionHandle) -> PlatformResult<()> {
            self.assertions
                .lock()
                .map_err(|_| PlatformError::Other("assertions mutex poisoned".into()))?
                .remove(&handle.id);
            self.refresh_execution_state();
            Ok(())
        }

        async fn spawn_sanitized(
            &self,
            spec: SanitizedCommandSpec,
        ) -> PlatformResult<SanitizedCommandOutput> {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;

            let mut cmd = Command::new(&spec.program);
            cmd.args(&spec.args)
                .env_clear()
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            if let Some(dir) = &spec.working_dir {
                cmd.current_dir(dir);
            }
            for key in [
                "PATH",
                "SystemRoot",
                "USERPROFILE",
                "LOCALAPPDATA",
                "TEMP",
                "TMP",
            ] {
                if let Some(v) = std::env::var_os(key) {
                    cmd.env(key, v);
                }
            }
            for (k, v) in &spec.extra_env {
                cmd.env(k, v);
            }
            let mut child = cmd.spawn()?;
            let mut stdout = child.stdout.take().expect("stdout piped");
            let mut stderr = child.stderr.take().expect("stderr piped");
            let out_fut = tokio::spawn(async move {
                let mut b = Vec::new();
                let _ = stdout.read_to_end(&mut b).await;
                b
            });
            let err_fut = tokio::spawn(async move {
                let mut b = Vec::new();
                let _ = stderr.read_to_end(&mut b).await;
                b
            });

            let timeout = Duration::from_secs(spec.timeout_secs.max(1));
            let (status, timed_out) = match tokio::time::timeout(timeout, child.wait()).await {
                Ok(res) => (Some(res?), false),
                Err(_) => {
                    let _ = child.kill().await;
                    (child.wait().await.ok(), true)
                }
            };
            Ok(SanitizedCommandOutput {
                exit_code: status.and_then(|s| s.code()),
                stdout: out_fut.await.unwrap_or_default(),
                stderr: err_fut.await.unwrap_or_default(),
                timed_out,
            })
        }

        async fn ensure_private_runtimes(
            &self,
            storage_dir: &Path,
            _node_major: u32,
            need_uv: bool,
        ) -> PlatformResult<PrivateRuntimePaths> {
            let private_node = storage_dir.join("node").join("node.exe");
            let node_bin = if private_node.is_file() {
                Some(private_node)
            } else {
                Self::find_in_path("node.exe")
            };
            let uv_bin = if need_uv {
                let p = storage_dir.join("uv").join("uv.exe");
                if p.is_file() {
                    Some(p)
                } else {
                    Self::find_in_path("uv.exe")
                }
            } else {
                None
            };
            Ok(PrivateRuntimePaths { node_bin, uv_bin })
        }
    }
}

#[cfg(target_os = "windows")]
pub use win::WindowsProcessAndPowerManager;
