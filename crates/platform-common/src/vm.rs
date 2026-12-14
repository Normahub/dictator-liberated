use std::path::{Path, PathBuf};
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncWrite};
use uuid::Uuid;

use crate::error::PlatformResult;

/// Detects the disk image format by inspecting the first 4 bytes for QCOW2 magic (`QFI\xfb`).
/// Defaults to `"raw"` if the file does not exist yet or cannot be read.
#[must_use]
pub fn detect_disk_format(path: &Path) -> &'static str {
    use std::io::Read;
    let Ok(mut file) = std::fs::File::open(path) else {
        return "raw";
    };
    let mut magic = [0u8; 4];
    if file.read_exact(&mut magic).is_ok() && magic == *b"QFI\xfb" {
        "qcow2"
    } else {
        "raw"
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiskKind {
    Base,
    Working,
    Maintenance,
    SeedIso,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskAttachment {
    pub kind: DiskKind,
    pub path: PathBuf,
    pub read_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedDir {
    pub tag: String,
    pub host_path: PathBuf,
    pub read_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmBootSpec {
    pub cpus: u32,
    pub ram_mb: u64,
    pub machine_id: Uuid,
    pub efi_vars_path: PathBuf,
    pub disks: Vec<DiskAttachment>,
    pub nat_enabled: bool,
    pub display_enabled: bool,
    pub vsock_cid: u32,
    pub serial_log_path: PathBuf,
    pub maint_serial_port: PathBuf,
    pub shared_dirs: Vec<SharedDir>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VmState {
    Starting,
    Running,
    Stopping,
    Stopped,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmExitStatus {
    pub code: Option<i32>,
    pub clean: bool,
    pub summary: String,
}

pub trait VsockStream: AsyncRead + AsyncWrite + Unpin + Send + Sync {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + Sync> VsockStream for T {}

pub struct VsockConnection {
    pub peer_cid: u32,
    pub peer_port: u32,
    pub stream: Box<dyn VsockStream>,
}

impl VsockConnection {
    /// Returns true if the guest connection originated from a privileged root reserved port (`512..=1023`).
    #[must_use]
    pub fn peer_is_privileged_port(&self) -> bool {
        (512..=1023).contains(&self.peer_port)
    }
}

#[async_trait]
pub trait VsockListener: Send + Sync {
    fn local_port(&self) -> u32;
    async fn accept(&self) -> PlatformResult<VsockConnection>;
}

#[async_trait]
pub trait VmInstance: Send + Sync {
    fn id(&self) -> Uuid;
    async fn state(&self) -> VmState;
    async fn graceful_shutdown(&self, timeout: Duration) -> PlatformResult<VmExitStatus>;
    async fn force_kill(&self) -> PlatformResult<()>;
    async fn set_balloon_mb(&self, target_mb: u64) -> PlatformResult<()>;
    async fn connect_vsock(&self, port: u32) -> PlatformResult<Box<dyn VsockStream>>;
    async fn listen_vsock(&self, port: u32) -> PlatformResult<Box<dyn VsockListener>>;
}

/// Contract 2.1: Hypervisor, Guest Isolation, and Vsock Engine.
#[async_trait]
pub trait VmDriver: Send + Sync {
    async fn create_vm(&self, spec: VmBootSpec) -> PlatformResult<Box<dyn VmInstance>>;
}
