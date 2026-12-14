//! Contract 2.1: Linux QEMU/KVM + vhost-vsock + OVMF hypervisor adapter.

pub use dictator_liberated_platform_common::vm::detect_disk_format;

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use dictator_liberated_platform_common::{
    DiskKind, PlatformError, PlatformResult, VmBootSpec, VmDriver, VmExitStatus, VmInstance,
    VmState, VsockConnection, VsockListener, VsockStream,
};
use tokio::io::unix::AsyncFd;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, ReadBuf};
use tokio::net::UnixStream;
use tokio::process::{Child, Command};
use tokio::sync::Mutex;
use uuid::Uuid;

const AF_VSOCK: libc::c_int = 40;
const VMADDR_CID_ANY: u32 = u32::MAX;

#[repr(C)]
#[derive(Clone, Copy)]
struct SockaddrVm {
    svm_family: libc::sa_family_t,
    svm_reserved1: u16,
    svm_port: u32,
    svm_cid: u32,
    svm_flags: u8,
    svm_zero: [u8; 3],
}

/// Host QEMU/KVM/OVMF capability probe result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QemuHostCapabilities {
    pub qemu_binary: Option<PathBuf>,
    pub ovmf_code_path: Option<PathBuf>,
    pub ovmf_vars_path: Option<PathBuf>,
    pub kvm_available: bool,
    pub vhost_vsock_available: bool,
}

fn private_linux_qemu_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(home) = std::env::var("DICTATOR_LIBERATED_HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            dirs.push(PathBuf::from(trimmed).join("runtimes").join("qemu"));
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            dirs.push(
                PathBuf::from(trimmed)
                    .join(".dictator-liberated")
                    .join("runtimes")
                    .join("qemu"),
            );
        }
    }
    dirs
}

impl QemuHostCapabilities {
    #[must_use]
    pub fn probe() -> Self {
        let private_dirs = private_linux_qemu_dirs();

        let mut qemu_binary = None;
        for dir in &private_dirs {
            for rel in ["bin/qemu-system-x86_64", "qemu-system-x86_64"] {
                let candidate = dir.join(rel);
                if candidate.is_file() {
                    qemu_binary = Some(candidate);
                    break;
                }
            }
            if qemu_binary.is_some() {
                break;
            }
        }
        if qemu_binary.is_none() {
            qemu_binary = find_in_path("qemu-system-x86_64");
        }

        let mut ovmf_code_path = None;
        let mut ovmf_vars_path = None;
        for dir in &private_dirs {
            let share = dir.join("share");
            let priv_pairs = [
                (share.join("edk2-x86_64-code.fd"), share.join("edk2-i386-vars.fd")),
                (share.join("OVMF_CODE.4m.fd"), share.join("OVMF_VARS.4m.fd")),
                (share.join("OVMF_CODE.fd"), share.join("OVMF_VARS.fd")),
                (
                    share.join("edk2/x64/OVMF_CODE.4m.fd"),
                    share.join("edk2/x64/OVMF_VARS.4m.fd"),
                ),
                (
                    share.join("edk2/x64/OVMF_CODE.fd"),
                    share.join("edk2/x64/OVMF_VARS.fd"),
                ),
            ];
            for (code_pb, vars_pb) in priv_pairs {
                if code_pb.is_file() {
                    ovmf_code_path = Some(code_pb);
                    if vars_pb.is_file() {
                        ovmf_vars_path = Some(vars_pb);
                    }
                    break;
                }
            }
            if ovmf_code_path.is_some() {
                break;
            }
        }

        let ovmf_pairs = [
            (
                "/usr/share/edk2/x64/OVMF_CODE.4m.fd",
                "/usr/share/edk2/x64/OVMF_VARS.4m.fd",
            ),
            (
                "/usr/share/edk2/x64/OVMF_CODE.fd",
                "/usr/share/edk2/x64/OVMF_VARS.fd",
            ),
            (
                "/usr/share/OVMF/OVMF_CODE_4M.fd",
                "/usr/share/OVMF/OVMF_VARS_4M.fd",
            ),
            ("/usr/share/OVMF/OVMF_CODE.fd", "/usr/share/OVMF/OVMF_VARS.fd"),
            (
                "/usr/share/edk2/ovmf/OVMF_CODE.fd",
                "/usr/share/edk2/ovmf/OVMF_VARS.fd",
            ),
            ("/usr/share/qemu/OVMF.fd", "/usr/share/qemu/OVMF_VARS.fd"),
        ];
        if ovmf_code_path.is_none() {
            for (code, vars) in ovmf_pairs {
                let code_pb = PathBuf::from(code);
                if code_pb.exists() {
                    ovmf_code_path = Some(code_pb);
                    let vars_pb = PathBuf::from(vars);
                    if vars_pb.exists() {
                        ovmf_vars_path = Some(vars_pb);
                    }
                    break;
                }
            }
        }

        let kvm_available = Path::new("/dev/kvm").exists()
            && std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open("/dev/kvm")
                .is_ok();
        let vhost_vsock_exists = Path::new("/dev/vhost-vsock").exists();
        let vhost_vsock_available = vhost_vsock_exists
            && std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open("/dev/vhost-vsock")
                .is_ok();
        if vhost_vsock_exists && !vhost_vsock_available {
            tracing::warn!(
                target: "dictator_liberated_platform_linux::vm_qemu",
                "/dev/vhost-vsock exists but lacks read/write permission for this user (e.g. root:root 0600); falling back without vhost-vsock. Add a udev rule granting rw access to enable vsock acceleration."
            );
        }

        Self {
            qemu_binary,
            ovmf_code_path,
            ovmf_vars_path,
            kvm_available,
            vhost_vsock_available,
        }
    }
}

fn find_in_path(binary: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(binary);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Pure helper that picks the first available guest VSOCK CID >= `requested_cid.max(3)`
/// not present in `busy_cids`.
#[must_use]
pub fn pick_available_vsock_cid(requested_cid: u32, busy_cids: &[u32]) -> u32 {
    let mut cid = requested_cid.max(3);
    while busy_cids.contains(&cid) {
        if cid == u32::MAX - 1 {
            break;
        }
        cid += 1;
    }
    cid
}

/// Scans `/proc` for running `qemu-system` processes and returns any `guest-cid=<N>` values in use.
fn scan_busy_vsock_cids() -> Vec<u32> {
    let mut busy = Vec::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return busy;
    };
    for entry in entries.flatten() {
        let fname = entry.file_name();
        let Some(pid_str) = fname.to_str() else {
            continue;
        };
        if pid_str.parse::<u32>().is_err() {
            continue;
        }
        let Ok(raw_cmd) = std::fs::read(entry.path().join("cmdline")) else {
            continue;
        };
        if raw_cmd.is_empty() {
            continue;
        }
        let cmdline = String::from_utf8_lossy(&raw_cmd);
        if !cmdline.contains("qemu-system") {
            continue;
        }
        for arg in cmdline.split('\0') {
            if let Some(idx) = arg.find("guest-cid=") {
                let tail = &arg[idx + "guest-cid=".len()..];
                let num_str = tail.split(',').next().unwrap_or(tail);
                if let Ok(cid) = num_str.parse::<u32>() {
                    busy.push(cid);
                }
            }
        }
    }
    busy
}

/// Dynamically checks if `requested_cid` is already used by another running `qemu-system`
/// process and increments CID if busy, preserving `requested_cid` when free.
#[must_use]
pub fn resolve_available_vsock_cid(requested_cid: u32) -> u32 {
    let busy = scan_busy_vsock_cids();
    pick_available_vsock_cid(requested_cid, &busy)
}

/// Builds deterministic QEMU command-line arguments from a `VmBootSpec` and probed capabilities.
#[must_use]
pub fn build_qemu_args(
    spec: &VmBootSpec,
    caps: &QemuHostCapabilities,
    qmp_socket_path: &Path,
) -> Vec<String> {
    let mut args = Vec::new();
    args.push("-name".into());
    args.push("dict-vm,debug-threads=on".into());
    if caps.kvm_available {
        args.push("-machine".into());
        args.push("q35,accel=kvm".into());
        args.push("-cpu".into());
        args.push("host".into());
    } else {
        args.push("-machine".into());
        args.push("q35".into());
        args.push("-accel".into());
        args.push("tcg,thread=multi".into());
        args.push("-cpu".into());
        args.push("max".into());
    }

    args.push("-smp".into());
    args.push(spec.cpus.max(1).to_string());
    args.push("-m".into());
    args.push(spec.ram_mb.max(256).to_string());
    args.push("-uuid".into());
    args.push(spec.machine_id.to_string());
    args.push("-nodefaults".into());

    if let Some(ovmf) = &caps.ovmf_code_path {
        args.push("-drive".into());
        args.push(format!(
            "if=pflash,format=raw,readonly=on,file={}",
            ovmf.display()
        ));
        args.push("-drive".into());
        args.push(format!(
            "if=pflash,format=raw,file={}",
            spec.efi_vars_path.display()
        ));
    }

    let mut root_bootindex_assigned = false;
    for (idx, disk) in spec.disks.iter().enumerate() {
        let id = format!("disk{idx}");
        match disk.kind {
            DiskKind::SeedIso => {
                args.push("-drive".into());
                args.push(format!(
                    "id={id},if=none,media=cdrom,readonly=on,file={}",
                    disk.path.display()
                ));
                args.push("-device".into());
                args.push(format!("ide-cd,drive={id}"));
            }
            DiskKind::Base | DiskKind::Working | DiskKind::Maintenance => {
                let fmt = detect_disk_format(&disk.path);
                let rw_opts = if disk.read_only {
                    ",readonly=on"
                } else {
                    ",discard=unmap,detect-zeroes=unmap"
                };
                args.push("-drive".into());
                args.push(format!(
                    "id={id},if=none,format={fmt}{rw_opts},file={}",
                    disk.path.display()
                ));
                args.push("-device".into());
                if !root_bootindex_assigned {
                    root_bootindex_assigned = true;
                    args.push(format!("virtio-blk-pci,drive={id},bootindex=1"));
                } else {
                    args.push(format!("virtio-blk-pci,drive={id}"));
                }
            }
        }
    }

    args.push("-device".into());
    args.push("virtio-rng-pci".into());
    args.push("-device".into());
    args.push("virtio-balloon-pci,id=balloon0,free-page-reporting=on".into());

    if caps.vhost_vsock_available {
        args.push("-device".into());
        args.push(format!("vhost-vsock-pci,guest-cid={}", spec.vsock_cid));
    }

    if spec.nat_enabled {
        args.push("-netdev".into());
        args.push("user,id=net0,ipv6=off".into());
        args.push("-device".into());
        args.push("virtio-net-pci,netdev=net0".into());
    } else {
        args.push("-nic".into());
        args.push("none".into());
    }

    if spec.display_enabled {
        args.push("-device".into());
        args.push("virtio-vga".into());
        args.push("-device".into());
        args.push("virtio-keyboard-pci".into());
        args.push("-device".into());
        args.push("virtio-mouse-pci".into());
        args.push("-vnc".into());
        args.push("127.0.0.1:0".into());
    } else {
        args.push("-display".into());
        args.push("none".into());
    }

    args.push("-chardev".into());
    args.push(format!(
        "file,id=serial0,path={}",
        spec.serial_log_path.display()
    ));
    args.push("-serial".into());
    args.push("chardev:serial0".into());

    args.push("-device".into());
    args.push("virtio-serial-pci".into());
    args.push("-chardev".into());
    args.push(format!(
        "socket,id=maint0,path={},server=on,wait=off",
        spec.maint_serial_port.display()
    ));
    args.push("-device".into());
    args.push("virtserialport,chardev=maint0,name=org.dictator-liberated.maintenance".into());

    for (idx, share) in spec.shared_dirs.iter().enumerate() {
        let ro = if share.read_only { ",readonly=on" } else { "" };
        let escaped_path = share.host_path.to_string_lossy().replace(',', ",,");
        args.push("-virtfs".into());
        args.push(format!(
            "local,id=fs{idx},path={escaped_path},security_model=none,mount_tag={}{ro}",
            share.tag
        ));
    }

    args.push("-qmp".into());
    args.push(format!(
        "unix:{},server=on,wait=off",
        qmp_socket_path.display()
    ));

    args
}

/// Async non-blocking Linux `AF_VSOCK` stream wrapper.
pub(crate) struct AfVsockStream {
    inner: AsyncFd<OwnedFd>,
}

impl AfVsockStream {
    fn from_raw_fd(fd: OwnedFd) -> PlatformResult<Self> {
        set_nonblocking(fd.as_raw_fd())?;
        // SAFETY: `fd` is an owned non-blocking socket descriptor registered for the lifetime of `AsyncFd`.
        let inner = unsafe { AsyncFd::register(fd) }
            .map_err(|e| PlatformError::Other(format!("vsock AsyncFd register failed: {e}")))?;
        Ok(Self { inner })
    }
}

impl AsyncRead for AfVsockStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        loop {
            let mut guard = match self.inner.poll_read_ready(cx) {
                Poll::Ready(Ok(g)) => g,
                Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
                Poll::Pending => return Poll::Pending,
            };
            let unfilled = buf.initialize_unfilled();
            let fd = self.inner.get_ref().as_raw_fd();
            // SAFETY: `unfilled` points to valid writable slice of `unfilled.len()` bytes.
            let n = unsafe { libc::recv(fd, unfilled.as_mut_ptr().cast(), unfilled.len(), 0) };
            if n >= 0 {
                buf.advance(n as usize);
                return Poll::Ready(Ok(()));
            }
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::WouldBlock {
                guard.clear_ready();
                continue;
            }
            return Poll::Ready(Err(err));
        }
    }
}

impl AsyncWrite for AfVsockStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        loop {
            let mut guard = match self.inner.poll_write_ready(cx) {
                Poll::Ready(Ok(g)) => g,
                Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
                Poll::Pending => return Poll::Pending,
            };
            let fd = self.inner.get_ref().as_raw_fd();
            // SAFETY: `buf` points to valid readable memory of `buf.len()` bytes.
            let n = unsafe { libc::send(fd, buf.as_ptr().cast(), buf.len(), libc::MSG_NOSIGNAL) };
            if n >= 0 {
                return Poll::Ready(Ok(n as usize));
            }
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::WouldBlock {
                guard.clear_ready();
                continue;
            }
            return Poll::Ready(Err(err));
        }
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let fd = self.inner.get_ref().as_raw_fd();
        // SAFETY: Valid owned file descriptor.
        let rc = unsafe { libc::shutdown(fd, libc::SHUT_WR) };
        if rc == 0 {
            Poll::Ready(Ok(()))
        } else {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::ENOTCONN) {
                Poll::Ready(Ok(()))
            } else {
                Poll::Ready(Err(err))
            }
        }
    }
}

struct AfVsockListener {
    port: u32,
    inner: AsyncFd<OwnedFd>,
}

#[async_trait]
impl VsockListener for AfVsockListener {
    fn local_port(&self) -> u32 {
        self.port
    }

    async fn accept(&self) -> PlatformResult<VsockConnection> {
        loop {
            let mut guard = self.inner.readable().await?;
            let fd = self.inner.get_ref().as_raw_fd();
            let mut addr = SockaddrVm {
                svm_family: AF_VSOCK as u16,
                svm_reserved1: 0,
                svm_port: 0,
                svm_cid: 0,
                svm_flags: 0,
                svm_zero: [0; 3],
            };
            let mut addr_len = std::mem::size_of::<SockaddrVm>() as libc::socklen_t;
            // SAFETY: `addr` and `addr_len` are valid stack-allocated output buffers.
            let client_fd = unsafe {
                libc::accept4(
                    fd,
                    (&raw mut addr).cast(),
                    &raw mut addr_len,
                    libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
                )
            };
            if client_fd >= 0 {
                // SAFETY: `client_fd` was just returned by `accept4`.
                let owned = unsafe { OwnedFd::from_raw_fd(client_fd) };
                let stream = AfVsockStream::from_raw_fd(owned)?;
                return Ok(VsockConnection {
                    peer_cid: addr.svm_cid,
                    peer_port: addr.svm_port,
                    stream: Box::new(stream),
                });
            }
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::WouldBlock {
                guard.clear_ready();
                continue;
            }
            return Err(PlatformError::Io(err));
        }
    }
}

fn set_nonblocking(fd: RawFd) -> PlatformResult<()> {
    // SAFETY: `fcntl(F_GETFL/F_SETFL)` on a valid descriptor.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return Err(PlatformError::Io(io::Error::last_os_error()));
    }
    let rc = unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) };
    if rc < 0 {
        return Err(PlatformError::Io(io::Error::last_os_error()));
    }
    Ok(())
}

pub(crate) async fn connect_af_vsock(cid: u32, port: u32) -> PlatformResult<AfVsockStream> {
    // SAFETY: Standard socket creation with AF_VSOCK.
    let raw = unsafe {
        libc::socket(
            AF_VSOCK,
            libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            0,
        )
    };
    if raw < 0 {
        return Err(PlatformError::Io(io::Error::last_os_error()));
    }
    // SAFETY: `raw` is a newly created descriptor.
    let owned = unsafe { OwnedFd::from_raw_fd(raw) };
    let addr = SockaddrVm {
        svm_family: AF_VSOCK as u16,
        svm_reserved1: 0,
        svm_port: port,
        svm_cid: cid,
        svm_flags: 0,
        svm_zero: [0; 3],
    };
    let rc = unsafe {
        libc::connect(
            owned.as_raw_fd(),
            (&raw const addr).cast(),
            std::mem::size_of::<SockaddrVm>() as libc::socklen_t,
        )
    };
    if rc < 0 {
        let err = io::Error::last_os_error();
        if err.raw_os_error() != Some(libc::EINPROGRESS) {
            return Err(PlatformError::Io(err));
        }
    }
    let stream = AfVsockStream::from_raw_fd(owned)?;
    stream.inner.writable().await?.retain_ready();
    let mut so_err: libc::c_int = 0;
    let mut len = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
    let opt_rc = unsafe {
        libc::getsockopt(
            stream.inner.get_ref().as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_ERROR,
            (&raw mut so_err).cast(),
            &raw mut len,
        )
    };
    if opt_rc < 0 {
        return Err(PlatformError::Io(io::Error::last_os_error()));
    }
    if so_err != 0 {
        return Err(PlatformError::Io(io::Error::from_raw_os_error(so_err)));
    }
    Ok(stream)
}

fn bind_af_vsock(port: u32) -> PlatformResult<AfVsockListener> {
    let raw = unsafe {
        libc::socket(
            AF_VSOCK,
            libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            0,
        )
    };
    if raw < 0 {
        return Err(PlatformError::Io(io::Error::last_os_error()));
    }
    let owned = unsafe { OwnedFd::from_raw_fd(raw) };
    let addr = SockaddrVm {
        svm_family: AF_VSOCK as u16,
        svm_reserved1: 0,
        svm_port: port,
        svm_cid: VMADDR_CID_ANY,
        svm_flags: 0,
        svm_zero: [0; 3],
    };
    let rc = unsafe {
        libc::bind(
            owned.as_raw_fd(),
            (&raw const addr).cast(),
            std::mem::size_of::<SockaddrVm>() as libc::socklen_t,
        )
    };
    if rc < 0 {
        return Err(PlatformError::Io(io::Error::last_os_error()));
    }
    let lrc = unsafe { libc::listen(owned.as_raw_fd(), 64) };
    if lrc < 0 {
        return Err(PlatformError::Io(io::Error::last_os_error()));
    }
    // SAFETY: `owned` is an owned non-blocking socket descriptor registered for the lifetime of `AsyncFd`.
    let inner = unsafe { AsyncFd::register(owned) }
        .map_err(|e| PlatformError::Other(format!("vsock AsyncFd register failed: {e}")))?;
    Ok(AfVsockListener { port, inner })
}

/// QEMU/KVM `VmDriver` implementation.
#[derive(Debug, Default, Clone)]
pub struct QemuVmDriver;

impl QemuVmDriver {
    #[must_use]
    pub fn capabilities(&self) -> QemuHostCapabilities {
        QemuHostCapabilities::probe()
    }
}

pub struct QemuVmInstance {
    id: Uuid,
    vsock_cid: u32,
    qmp_socket_path: PathBuf,
    maint_socket_path: PathBuf,
    state: Arc<Mutex<VmState>>,
    child: Arc<Mutex<Option<Child>>>,
}

impl QemuVmInstance {
    async fn send_qmp_command(&self, command_json: &str) -> PlatformResult<()> {
        tokio::time::timeout(Duration::from_secs(5), async {
            let stream = UnixStream::connect(&self.qmp_socket_path).await?;
            let (reader, mut writer) = stream.into_split();
            let mut lines = BufReader::new(reader).lines();
            let _greeting = lines.next_line().await?;
            writer
                .write_all(b"{\"execute\":\"qmp_capabilities\"}\r\n")
                .await?;
            let _caps_reply = lines.next_line().await?;
            writer.write_all(command_json.as_bytes()).await?;
            writer.write_all(b"\r\n").await?;
            let _cmd_reply = lines.next_line().await?;
            Ok::<(), PlatformError>(())
        })
        .await
        .map_err(|_| PlatformError::Other("QMP command timed out after 5s".into()))?
    }
}

#[async_trait]
impl VmInstance for QemuVmInstance {
    fn id(&self) -> Uuid {
        self.id
    }

    async fn state(&self) -> VmState {
        let mut child_guard = self.child.lock().await;
        if let Some(child) = child_guard.as_mut() {
            if let Ok(Some(status)) = child.try_wait() {
                let mut state_guard = self.state.lock().await;
                if status.success() {
                    tracing::info!(
                        vm_id = %self.id,
                        status = %status,
                        "QEMU process exited cleanly"
                    );
                    *state_guard = VmState::Stopped;
                } else {
                    tracing::warn!(
                        vm_id = %self.id,
                        status = %status,
                        "QEMU process exited unexpectedly with non-zero status"
                    );
                    *state_guard = VmState::Failed;
                }
            }
        }
        *self.state.lock().await
    }

    async fn graceful_shutdown(&self, timeout: Duration) -> PlatformResult<VmExitStatus> {
        {
            let mut state_guard = self.state.lock().await;
            *state_guard = VmState::Stopping;
        }
        tracing::info!(
            vm_id = %self.id,
            timeout_secs = timeout.as_secs(),
            "Sending QMP ACPI system_powerdown for graceful guest flush and shutdown"
        );
        let qmp_ok = self
            .send_qmp_command("{\"execute\":\"system_powerdown\"}")
            .await
            .is_ok();

        // Give ACPI shutdown enough clean flush time for guest journald/ext4 sync before force_kill.
        let effective_timeout = if qmp_ok {
            timeout.max(Duration::from_secs(8))
        } else {
            timeout
        };
        let deadline = Instant::now() + effective_timeout;
        loop {
            let mut child_guard = self.child.lock().await;
            if let Some(child) = child_guard.as_mut() {
                if let Some(status) = child.try_wait()? {
                    *self.state.lock().await = VmState::Stopped;
                    let _ = tokio::fs::remove_file(&self.qmp_socket_path).await;
                    let _ = tokio::fs::remove_file(&self.maint_socket_path).await;
                    tracing::info!(
                        vm_id = %self.id,
                        status = %status,
                        "QEMU exited after ACPI graceful shutdown"
                    );
                    return Ok(VmExitStatus {
                        code: status.code(),
                        clean: status.success(),
                        summary: format!("QEMU exited with status {status}"),
                    });
                }
            } else {
                *self.state.lock().await = VmState::Stopped;
                return Ok(VmExitStatus {
                    code: Some(0),
                    clean: true,
                    summary: "QEMU instance already exited".into(),
                });
            }
            drop(child_guard);
            if Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }

        tracing::warn!(
            vm_id = %self.id,
            waited_secs = effective_timeout.as_secs(),
            "QEMU did not exit within graceful ACPI shutdown window; forcing kill"
        );
        self.force_kill().await?;
        Ok(VmExitStatus {
            code: None,
            clean: false,
            summary: "QEMU forced kill after graceful shutdown timeout".into(),
        })
    }

    async fn force_kill(&self) -> PlatformResult<()> {
        let mut child_guard = self.child.lock().await;
        if let Some(child) = child_guard.as_mut() {
            let _ = child.kill().await;
            let _ = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
        }
        *child_guard = None;
        *self.state.lock().await = VmState::Stopped;
        let _ = tokio::fs::remove_file(&self.qmp_socket_path).await;
        let _ = tokio::fs::remove_file(&self.maint_socket_path).await;
        Ok(())
    }

    async fn set_balloon_mb(&self, target_mb: u64) -> PlatformResult<()> {
        let bytes = target_mb.saturating_mul(1024 * 1024);
        let cmd = format!("{{\"execute\":\"balloon\",\"arguments\":{{\"value\":{bytes}}}}}");
        self.send_qmp_command(&cmd).await
    }

    async fn connect_vsock(&self, port: u32) -> PlatformResult<Box<dyn VsockStream>> {
        let stream = connect_af_vsock(self.vsock_cid, port).await?;
        Ok(Box::new(stream))
    }

    async fn listen_vsock(&self, port: u32) -> PlatformResult<Box<dyn VsockListener>> {
        let listener = bind_af_vsock(port)?;
        Ok(Box::new(listener))
    }
}

async fn reap_orphaned_qemu_for_disks(vm_dir: &Path, disk_paths: &[PathBuf]) {
    // 1. Try polite QMP quit on any live qmp-*.sock in vm_dir first.
    if let Ok(mut rd) = tokio::fs::read_dir(vm_dir).await {
        while let Ok(Some(entry)) = rd.next_entry().await {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("qmp-") && name.ends_with(".sock") {
                let path = entry.path();
                if let Ok(Ok(mut stream)) =
                    tokio::time::timeout(Duration::from_millis(300), UnixStream::connect(&path))
                        .await
                {
                    let _ = stream
                        .write_all(
                            b"{\"execute\":\"qmp_capabilities\"}\r\n{\"execute\":\"quit\"}\r\n",
                        )
                        .await;
                    let _ = stream.flush().await;
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
            }
        }
    }

    if disk_paths.is_empty() {
        return;
    }
    let needles: Vec<String> = disk_paths
        .iter()
        .map(|p| p.display().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if needles.is_empty() {
        return;
    }

    // 2. Scan /proc for any orphaned qemu-system process still holding our exact writable disk path.
    let self_pid = std::process::id();
    let victim_pids: Vec<i32> = tokio::task::spawn_blocking(move || {
        let mut found: Vec<i32> = Vec::new();
        if let Ok(entries) = std::fs::read_dir("/proc") {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(pid_str) = name.to_str() else {
                    continue;
                };
                let Ok(pid_u32) = pid_str.parse::<u32>() else {
                    continue;
                };
                if pid_u32 == self_pid || pid_u32 <= 1 {
                    continue;
                }
                let Ok(raw_cmd) = std::fs::read(entry.path().join("cmdline")) else {
                    continue;
                };
                if raw_cmd.is_empty() {
                    continue;
                }
                let cmdline = String::from_utf8_lossy(&raw_cmd).replace('\0', " ");
                if cmdline.contains("qemu-system") && needles.iter().any(|n| cmdline.contains(n)) {
                    if let Ok(pid_i32) = i32::try_from(pid_u32) {
                        found.push(pid_i32);
                    }
                }
            }
        }
        found
    })
    .await
    .unwrap_or_default();

    if victim_pids.is_empty() {
        return;
    }

    for &pid in &victim_pids {
        // SAFETY: Valid positive PID of an orphaned Dictator QEMU process matching our disk path.
        unsafe {
            libc::kill(pid, libc::SIGTERM);
        }
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        let any_alive = victim_pids
            .iter()
            .any(|pid| Path::new(&format!("/proc/{pid}")).exists());
        if !any_alive {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    for &pid in &victim_pids {
        if Path::new(&format!("/proc/{pid}")).exists() {
            // SAFETY: Force-kill unresponsive orphaned Dictator QEMU still holding disk lock.
            unsafe {
                libc::kill(pid, libc::SIGKILL);
            }
        }
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
}

#[async_trait]
impl VmDriver for QemuVmDriver {
    async fn create_vm(&self, mut spec: VmBootSpec) -> PlatformResult<Box<dyn VmInstance>> {
        let caps = QemuHostCapabilities::probe();
        let qemu_bin = caps.qemu_binary.as_ref().ok_or_else(|| {
            PlatformError::NotFound("qemu-system binary not found in PATH".into())
        })?;
        if caps.vhost_vsock_available {
            let requested = spec.vsock_cid;
            let resolved = resolve_available_vsock_cid(requested);
            if resolved != requested {
                tracing::warn!(
                    requested_cid = requested,
                    resolved_cid = resolved,
                    "Requested VSOCK guest CID is already in use by another QEMU process; using next free CID"
                );
                spec.vsock_cid = resolved;
            }
        }
        let vm_dir = spec
            .serial_log_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(std::env::temp_dir);
        tokio::fs::create_dir_all(&vm_dir).await?;
        let writable_disks: Vec<PathBuf> = spec
            .disks
            .iter()
            .filter(|d| !d.read_only)
            .map(|d| d.path.clone())
            .collect();
        reap_orphaned_qemu_for_disks(&vm_dir, &writable_disks).await;
        if caps.ovmf_code_path.is_some() {
            let needs_efi_vars = match tokio::fs::metadata(&spec.efi_vars_path).await {
                Ok(meta) => meta.len() == 0,
                Err(_) => true,
            };
            if needs_efi_vars {
                if let Some(parent) = spec.efi_vars_path.parent() {
                    tokio::fs::create_dir_all(parent).await?;
                }
                if let Some(vars_template) = &caps.ovmf_vars_path {
                    tokio::fs::copy(vars_template, &spec.efi_vars_path).await?;
                } else {
                    return Err(PlatformError::NotFound(
                        "OVMF_VARS template firmware not found for UEFI VM boot".into(),
                    ));
                }
            }
        }
        let qmp_socket_path = vm_dir.join(format!("qmp-{}.sock", spec.machine_id));
        if qmp_socket_path.exists() {
            let _ = tokio::fs::remove_file(&qmp_socket_path).await;
        }
        let maint_socket_path = spec.maint_serial_port.clone();
        if maint_socket_path.exists() {
            let _ = tokio::fs::remove_file(&maint_socket_path).await;
        }
        // Rotate previous VM logs before QEMU truncates/opens them.
        if tokio::fs::metadata(&spec.serial_log_path)
            .await
            .is_ok_and(|m| m.len() > 0)
        {
            let prev_console = vm_dir.join("console.prev.log");
            let _ = tokio::fs::rename(&spec.serial_log_path, &prev_console).await;
        }
        let stderr_log_path = vm_dir.join("qemu-stderr.log");
        if tokio::fs::metadata(&stderr_log_path)
            .await
            .is_ok_and(|m| m.len() > 0)
        {
            let prev_stderr = vm_dir.join("qemu-stderr.prev.log");
            let _ = tokio::fs::rename(&stderr_log_path, &prev_stderr).await;
        }
        let stderr_file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&stderr_log_path)?;

        let args = build_qemu_args(&spec, &caps, &qmp_socket_path);
        tracing::info!(
            vm_id = %spec.machine_id,
            qemu_bin = %qemu_bin.display(),
            cpus = spec.cpus,
            ram_mb = spec.ram_mb,
            vsock_cid = spec.vsock_cid,
            kvm = caps.kvm_available,
            vhost_vsock = caps.vhost_vsock_available,
            "Launching QEMU VM instance"
        );
        let mut cmd = Command::new(qemu_bin);
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::from(stderr_file))
            .kill_on_drop(true);
        // Ensure Linux kernel terminates QEMU automatically if Dictator exits or is force-killed.
        // SAFETY: `prctl(PR_SET_PDEATHSIG, SIGTERM)` is async-signal-safe in `pre_exec`.
        unsafe {
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
        let mut child = cmd.spawn()?;

        // Catch immediate QEMU configuration/firmware startup failures cleanly instead of waiting for readiness timeout.
        tokio::time::sleep(Duration::from_millis(150)).await;
        if let Some(status) = child.try_wait()? {
            let stderr_text = tokio::fs::read_to_string(&stderr_log_path)
                .await
                .unwrap_or_default();
            let detail = stderr_text.trim();
            tracing::error!(
                vm_id = %spec.machine_id,
                status = %status,
                stderr = %detail,
                "QEMU exited immediately after launch"
            );
            return Err(PlatformError::Other(if detail.is_empty() {
                format!("QEMU exited immediately with status {status}")
            } else {
                format!("QEMU exited immediately ({status}): {detail}")
            }));
        }

        Ok(Box::new(QemuVmInstance {
            id: spec.machine_id,
            vsock_cid: spec.vsock_cid,
            qmp_socket_path,
            maint_socket_path,
            state: Arc::new(Mutex::new(VmState::Running)),
            child: Arc::new(Mutex::new(Some(child))),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dictator_liberated_platform_common::DiskAttachment;

    #[test]
    fn detect_disk_format_distinguishes_qcow2_and_raw() {
        let dir = std::env::temp_dir().join(format!(
            "dictator-vm-qemu-fmt-{}-{}",
            std::process::id(),
            Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let missing = dir.join("does-not-exist.img");
        assert_eq!(detect_disk_format(&missing), "raw");

        let qcow = dir.join("working.qcow2");
        std::fs::write(&qcow, b"QFI\xfb\x00\x00\x00\x03").unwrap();
        assert_eq!(detect_disk_format(&qcow), "qcow2");

        let raw = dir.join("working.raw");
        std::fs::write(&raw, b"\xeb\x63\x90\x00MBR-RAW").unwrap();
        assert_eq!(detect_disk_format(&raw), "raw");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn build_qemu_args_sets_qcow2_discard_bootindex_balloon_and_debug_threads() {
        let dir = std::env::temp_dir().join(format!(
            "dictator-vm-qemu-args-{}-{}",
            std::process::id(),
            Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let qcow = dir.join("working.img");
        std::fs::write(&qcow, b"QFI\xfb\x00\x00\x00\x03").unwrap();

        let spec = VmBootSpec {
            cpus: 2,
            ram_mb: 2048,
            machine_id: Uuid::nil(),
            efi_vars_path: dir.join("efivars.fd"),
            disks: vec![
                DiskAttachment {
                    kind: DiskKind::Working,
                    path: qcow.clone(),
                    read_only: false,
                },
                DiskAttachment {
                    kind: DiskKind::SeedIso,
                    path: dir.join("seed.iso"),
                    read_only: true,
                },
            ],
            nat_enabled: false,
            display_enabled: false,
            vsock_cid: 3,
            serial_log_path: dir.join("console.log"),
            maint_serial_port: dir.join("maint.sock"),
            shared_dirs: Vec::new(),
        };
        let caps = QemuHostCapabilities {
            qemu_binary: Some(PathBuf::from("/usr/bin/qemu-system-x86_64")),
            ovmf_code_path: None,
            ovmf_vars_path: None,
            kvm_available: true,
            vhost_vsock_available: true,
        };

        let args = build_qemu_args(&spec, &caps, &dir.join("qmp.sock"));
        let joined = args.join(" ");
        assert!(joined.contains("-name dict-vm,debug-threads=on"));
        assert!(joined.contains("format=qcow2,discard=unmap,detect-zeroes=unmap"));
        assert!(joined.contains("virtio-blk-pci,drive=disk0,bootindex=1"));
        assert!(joined.contains("ide-cd,drive=disk1"));
        assert!(!joined.contains("ide-cd,drive=disk1,bootindex"));
        assert!(joined.contains("virtio-balloon-pci,id=balloon0,free-page-reporting=on"));
        assert!(joined.contains("vhost-vsock-pci,guest-cid=3"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pick_available_vsock_cid_preserves_free_and_increments_busy() {
        assert_eq!(pick_available_vsock_cid(3, &[]), 3);
        assert_eq!(pick_available_vsock_cid(3, &[4, 5]), 3);
        assert_eq!(pick_available_vsock_cid(3, &[3]), 4);
        assert_eq!(pick_available_vsock_cid(3, &[3, 4, 6]), 5);
    }
}
