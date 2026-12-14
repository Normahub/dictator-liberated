use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::PlatformResult;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PowerAssertionKind {
    IdleSleepInhibit,
    DictationLatency,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PowerAssertionHandle {
    pub id: u64,
    pub kind: PowerAssertionKind,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SanitizedCommandSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub working_dir: Option<PathBuf>,
    pub extra_env: BTreeMap<String, String>,
    pub timeout_secs: u64,
    pub grace_kill_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SanitizedCommandOutput {
    pub exit_code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub timed_out: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrivateRuntimePaths {
    pub node_bin: Option<PathBuf>,
    pub uv_bin: Option<PathBuf>,
}

/// Contract 2.7: Process, Signal, Sleep Inhibition & Private Runtime Management.
#[async_trait]
pub trait ProcessAndPowerManager: Send + Sync {
    async fn install_signal_handlers(&self, watchdog_secs: u64) -> PlatformResult<()>;
    async fn acquire_idle_sleep_inhibit(
        &self,
        reason: &str,
    ) -> PlatformResult<PowerAssertionHandle>;
    async fn acquire_dictation_latency_assertion(
        &self,
        reason: &str,
    ) -> PlatformResult<PowerAssertionHandle>;
    async fn check_assertion_alive(&self, handle: &PowerAssertionHandle) -> PlatformResult<bool>;
    async fn release_assertion(&self, handle: PowerAssertionHandle) -> PlatformResult<()>;
    async fn spawn_sanitized(
        &self,
        spec: SanitizedCommandSpec,
    ) -> PlatformResult<SanitizedCommandOutput>;
    async fn ensure_private_runtimes(
        &self,
        storage_dir: &Path,
        node_major: u32,
        need_uv: bool,
    ) -> PlatformResult<PrivateRuntimePaths>;
}
