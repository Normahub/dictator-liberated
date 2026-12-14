//! Contract 2.7: Linux process management, signal handlers + 45s watchdog, logind sleep inhibit & private runtime checks.

use std::collections::HashMap;
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use dictator_liberated_platform_common::{
    PlatformError, PlatformResult, PowerAssertionHandle, PowerAssertionKind, PrivateRuntimePaths,
    ProcessAndPowerManager, SanitizedCommandOutput, SanitizedCommandSpec,
};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::watch;
use zbus::{Connection, Proxy};

const BLOCKED_ENV_VARS: &[&str] = &[
    "LD_PRELOAD",
    "LD_LIBRARY_PATH",
    "LD_AUDIT",
    "LD_DEBUG",
    "DYLD_INSERT_LIBRARIES",
    "DYLD_LIBRARY_PATH",
    "DYLD_FRAMEWORK_PATH",
    "PYTHONINSPECT",
    "PYTHONSTARTUP",
    "PYTHONPATH",
    "NODE_OPTIONS",
    "BASH_ENV",
    "ENV",
    "ZDOTDIR",
];

const BLOCKED_ENV_PREFIXES: &[&str] = &["LD_", "DYLD_", "PYTHON", "NODE_OPTIONS"];

type ShutdownCallback = Box<dyn FnOnce() + Send + 'static>;

fn global_shutdown_channel() -> &'static (watch::Sender<bool>, Mutex<Option<ShutdownCallback>>) {
    static GLOBAL_SHUTDOWN: OnceLock<(watch::Sender<bool>, Mutex<Option<ShutdownCallback>>)> =
        OnceLock::new();
    GLOBAL_SHUTDOWN.get_or_init(|| {
        let (tx, _rx) = watch::channel(false);
        (tx, Mutex::new(None))
    })
}

/// Subscribes to process-wide `SIGINT`/`SIGTERM`/`SIGHUP` notifications on Linux.
#[must_use]
pub fn subscribe_shutdown_signal() -> watch::Receiver<bool> {
    global_shutdown_channel().0.subscribe()
}

/// Registers a one-shot callback invoked immediately when `SIGINT`/`SIGTERM`/`SIGHUP` is received
/// (before the emergency watchdog timer expires). If a signal has already been received, `cb` is
/// invoked immediately.
pub fn register_shutdown_callback<F: FnOnce() + Send + 'static>(cb: F) {
    let (tx, slot) = global_shutdown_channel();
    let already_triggered = *tx.borrow();
    if already_triggered {
        cb();
        return;
    }
    if let Ok(mut guard) = slot.lock() {
        if *tx.borrow() {
            drop(guard);
            cb();
        } else {
            *guard = Some(Box::new(cb));
        }
    }
}

fn fire_global_shutdown_signal() {
    let (tx, slot) = global_shutdown_channel();
    let _ = tx.send(true);
    let cb = slot.lock().ok().and_then(|mut g| g.take());
    if let Some(cb) = cb {
        cb();
    }
}

struct AssertionRecord {
    kind: PowerAssertionKind,
    inhibit_fd: Option<OwnedFd>,
}

pub struct LinuxProcessAndPowerManager {
    next_id: AtomicU64,
    signals_installed: AtomicBool,
    assertions: Arc<Mutex<HashMap<u64, AssertionRecord>>>,
    shutdown_tx: watch::Sender<bool>,
    shutdown_callback: Arc<Mutex<Option<ShutdownCallback>>>,
    signal_task: Mutex<Option<tokio::task::AbortHandle>>,
}

impl Default for LinuxProcessAndPowerManager {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for LinuxProcessAndPowerManager {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.signal_task.lock() {
            if let Some(handle) = guard.take() {
                handle.abort();
            }
        }
    }
}

impl LinuxProcessAndPowerManager {
    #[must_use]
    pub fn new() -> Self {
        let (shutdown_tx, _) = watch::channel(false);
        Self {
            next_id: AtomicU64::new(1),
            signals_installed: AtomicBool::new(false),
            assertions: Arc::new(Mutex::new(HashMap::new())),
            shutdown_tx,
            shutdown_callback: Arc::new(Mutex::new(None)),
            signal_task: Mutex::new(None),
        }
    }

    #[must_use]
    pub fn subscribe_shutdown(&self) -> watch::Receiver<bool> {
        self.shutdown_tx.subscribe()
    }

    pub fn set_shutdown_callback<F: FnOnce() + Send + 'static>(&self, cb: F) {
        if *self.shutdown_tx.borrow() {
            cb();
            return;
        }
        if let Ok(mut guard) = self.shutdown_callback.lock() {
            if *self.shutdown_tx.borrow() {
                drop(guard);
                cb();
            } else {
                *guard = Some(Box::new(cb));
            }
        }
    }

    fn trigger_instance_shutdown(
        shutdown_tx: &watch::Sender<bool>,
        shutdown_callback: &Mutex<Option<ShutdownCallback>>,
    ) {
        let _ = shutdown_tx.send(true);
        let cb = shutdown_callback.lock().ok().and_then(|mut g| g.take());
        if let Some(cb) = cb {
            cb();
        }
        fire_global_shutdown_signal();
    }

    async fn try_logind_inhibit(&self, what: &str, reason: &str) -> Option<OwnedFd> {
        let conn = Connection::system().await.ok()?;
        let proxy = Proxy::new(
            &conn,
            "org.freedesktop.login1",
            "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager",
        )
        .await
        .ok()?;
        let fd: zbus::zvariant::OwnedFd = proxy
            .call("Inhibit", &(what, "Dictator", reason, "block"))
            .await
            .ok()?;
        Some(OwnedFd::from(fd))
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

    fn node_matches_major(node_bin: &Path, major: u32) -> bool {
        let Ok(out) = std::process::Command::new(node_bin)
            .arg("--version")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        else {
            return false;
        };
        if !out.status.success() {
            return false;
        }
        let ver = String::from_utf8_lossy(&out.stdout);
        let trimmed = ver.trim().trim_start_matches('v');
        trimmed
            .split('.')
            .next()
            .and_then(|m| m.parse::<u32>().ok())
            .is_some_and(|m| m >= major)
    }
}

#[async_trait]
impl ProcessAndPowerManager for LinuxProcessAndPowerManager {
    async fn install_signal_handlers(&self, watchdog_secs: u64) -> PlatformResult<()> {
        // Suppress SIGPIPE process-wide so broken sockets return EPIPE cleanly.
        // SAFETY: `SIG_IGN` is standard POSIX signal disposition for SIGPIPE.
        unsafe {
            libc::signal(libc::SIGPIPE, libc::SIG_IGN);
        }

        if self.signals_installed.swap(true, Ordering::SeqCst) {
            return Ok(());
        }

        let effective_watchdog = if watchdog_secs == 0 {
            45
        } else {
            watchdog_secs
        };
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let shutdown_tx = self.shutdown_tx.clone();
            let shutdown_callback = Arc::clone(&self.shutdown_callback);
            let join = handle.spawn(async move {
                use tokio::signal::unix::{signal, SignalKind};
                let mut sigint = signal(SignalKind::interrupt()).ok();
                let mut sigterm = signal(SignalKind::terminate()).ok();
                let mut sighup = signal(SignalKind::hangup()).ok();

                tokio::select! {
                    _ = async {
                        if let Some(s) = sigint.as_mut() {
                            s.recv().await;
                        } else {
                            std::future::pending::<()>().await;
                        }
                    } => {},
                    _ = async {
                        if let Some(s) = sigterm.as_mut() {
                            s.recv().await;
                        } else {
                            std::future::pending::<()>().await;
                        }
                    } => {},
                    _ = async {
                        if let Some(s) = sighup.as_mut() {
                            s.recv().await;
                        } else {
                            std::future::pending::<()>().await;
                        }
                    } => {},
                }

                tracing::warn!(
                    watchdog_secs = effective_watchdog,
                    "signal received; triggering graceful shutdown and arming emergency watchdog"
                );
                Self::trigger_instance_shutdown(&shutdown_tx, &shutdown_callback);

                // Emergency fallback ONLY if graceful app_handle.exit(0) fails to exit within watchdog_secs.
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(effective_watchdog));
                    // SAFETY: Emergency watchdog exit after timeout.
                    unsafe { libc::_exit(143) };
                });
            });
            if let Ok(mut guard) = self.signal_task.lock() {
                *guard = Some(join.abort_handle());
            }
        }
        Ok(())
    }

    async fn acquire_idle_sleep_inhibit(
        &self,
        reason: &str,
    ) -> PlatformResult<PowerAssertionHandle> {
        let fd = self.try_logind_inhibit("idle", reason).await;
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        self.assertions
            .lock()
            .map_err(|_| PlatformError::Other("assertions mutex poisoned".into()))?
            .insert(
                id,
                AssertionRecord {
                    kind: PowerAssertionKind::IdleSleepInhibit,
                    inhibit_fd: fd,
                },
            );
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
        let fd = self.try_logind_inhibit("sleep:idle", reason).await;
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        self.assertions
            .lock()
            .map_err(|_| PlatformError::Other("assertions mutex poisoned".into()))?
            .insert(
                id,
                AssertionRecord {
                    kind: PowerAssertionKind::DictationLatency,
                    inhibit_fd: fd,
                },
            );
        Ok(PowerAssertionHandle {
            id,
            kind: PowerAssertionKind::DictationLatency,
            reason: reason.to_string(),
        })
    }

    async fn check_assertion_alive(&self, handle: &PowerAssertionHandle) -> PlatformResult<bool> {
        let guard = self
            .assertions
            .lock()
            .map_err(|_| PlatformError::Other("assertions mutex poisoned".into()))?;
        let Some(rec) = guard.get(&handle.id) else {
            return Ok(false);
        };
        if rec.kind != handle.kind {
            return Ok(false);
        }
        if let Some(fd) = &rec.inhibit_fd {
            // SAFETY: `F_GETFD` verifies descriptor is still open.
            let rc = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFD) };
            return Ok(rc >= 0);
        }
        Ok(true)
    }

    async fn release_assertion(&self, handle: PowerAssertionHandle) -> PlatformResult<()> {
        self.assertions
            .lock()
            .map_err(|_| PlatformError::Other("assertions mutex poisoned".into()))?
            .remove(&handle.id);
        Ok(())
    }

    async fn spawn_sanitized(
        &self,
        spec: SanitizedCommandSpec,
    ) -> PlatformResult<SanitizedCommandOutput> {
        let mut cmd = Command::new(&spec.program);
        cmd.args(&spec.args)
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        if let Some(dir) = &spec.working_dir {
            cmd.current_dir(dir);
        }
        for key in ["PATH", "HOME", "USER", "LANG", "TERM", "TZ"] {
            if let Some(val) = std::env::var_os(key) {
                cmd.env(key, val);
            }
        }
        for (k, v) in &spec.extra_env {
            let upper = k.to_ascii_uppercase();
            if BLOCKED_ENV_VARS.contains(&upper.as_str())
                || BLOCKED_ENV_PREFIXES.iter().any(|p| upper.starts_with(p))
            {
                continue;
            }
            cmd.env(k, v);
        }

        // SAFETY: `prctl(PR_SET_PDEATHSIG, SIGTERM)` ensures child dies if parent dies unexpectedly.
        unsafe {
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }

        let mut child = cmd.spawn()?;
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| PlatformError::Other("missing child stdout".into()))?;
        let mut stderr = child
            .stderr
            .take()
            .ok_or_else(|| PlatformError::Other("missing child stderr".into()))?;

        let out_task = tokio::spawn(async move {
            let mut buf = Vec::new();
            let _ = stdout.read_to_end(&mut buf).await;
            buf
        });
        let err_task = tokio::spawn(async move {
            let mut buf = Vec::new();
            let _ = stderr.read_to_end(&mut buf).await;
            buf
        });

        let timeout_dur = Duration::from_secs(spec.timeout_secs.max(1));
        let grace_dur = Duration::from_secs(if spec.grace_kill_secs == 0 {
            5
        } else {
            spec.grace_kill_secs
        });

        let (status, timed_out) = match tokio::time::timeout(timeout_dur, child.wait()).await {
            Ok(res) => (Some(res?), false),
            Err(_) => {
                if let Some(pid) = child.id() {
                    // SAFETY: Sending SIGTERM to valid live child pid.
                    unsafe {
                        libc::kill(pid as libc::pid_t, libc::SIGTERM);
                    }
                }
                match tokio::time::timeout(grace_dur, child.wait()).await {
                    Ok(res) => (res.ok(), true),
                    Err(_) => {
                        let _ = child.kill().await;
                        (child.wait().await.ok(), true)
                    }
                }
            }
        };

        let stdout_bytes = out_task.await.unwrap_or_default();
        let stderr_bytes = err_task.await.unwrap_or_default();

        Ok(SanitizedCommandOutput {
            exit_code: status.and_then(|s| s.code()),
            stdout: stdout_bytes,
            stderr: stderr_bytes,
            timed_out,
        })
    }

    async fn ensure_private_runtimes(
        &self,
        storage_dir: &Path,
        node_major: u32,
        need_uv: bool,
    ) -> PlatformResult<PrivateRuntimePaths> {
        let private_node = storage_dir.join("node").join("bin").join("node");
        let node_bin =
            if private_node.is_file() && Self::node_matches_major(&private_node, node_major) {
                Some(private_node)
            } else {
                Self::find_in_path("node").filter(|p| Self::node_matches_major(p, node_major))
            };

        let uv_bin = if need_uv {
            let private_uv = storage_dir.join("uv").join("uv");
            if private_uv.is_file() {
                Some(private_uv)
            } else {
                Self::find_in_path("uv")
            }
        } else {
            None
        };

        Ok(PrivateRuntimePaths { node_bin, uv_bin })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shutdown_notification_invokes_callback_and_updates_watch() {
        let mgr = LinuxProcessAndPowerManager::new();
        let rx = mgr.subscribe_shutdown();
        assert!(!*rx.borrow());

        let called = Arc::new(AtomicBool::new(false));
        let called_clone = Arc::clone(&called);
        mgr.set_shutdown_callback(move || {
            called_clone.store(true, Ordering::SeqCst);
        });

        let _ = mgr.shutdown_tx.send(true);
        if let Some(cb) = mgr.shutdown_callback.lock().unwrap().take() {
            cb();
        }
        assert!(*rx.borrow());
        assert!(called.load(Ordering::SeqCst));
    }
}
