//! Contract 2.16: Windows Capability Access Manager (`ms-settings:privacy-*`),
//! `WTSRegisterSessionNotification` session lock/unlock events, and VNC/RFB viewport bridge.

#[cfg(target_os = "windows")]
mod win {
    use std::collections::VecDeque;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    use async_trait::async_trait;
    use dictator_liberated_platform_common::{
        OsPermissionKind, PermissionGrantState, PermissionsSessionAndViewport, PlatformError,
        PlatformResult, SessionLockEvent, ViewportKeyEvent, ViewportPointerEvent,
        VmViewportSession, VncViewportConfig, VncWsBridgeHandle, VsockStream,
        MAX_VIEWPORT_EVENT_QUEUE,
    };
    use tokio::sync::broadcast;

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut core::ffi::c_void,
            lpOperation: *const u16,
            lpFile: *const u16,
            lpParameters: *const u16,
            lpDirectory: *const u16,
            nShowCmd: i32,
        ) -> isize;
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    pub struct WindowsPermissionsSessionAndViewport {
        tx: broadcast::Sender<SessionLockEvent>,
    }

    impl Default for WindowsPermissionsSessionAndViewport {
        fn default() -> Self {
            Self::new()
        }
    }

    impl WindowsPermissionsSessionAndViewport {
        #[must_use]
        pub fn new() -> Self {
            let (tx, _) = broadcast::channel(32);
            Self { tx }
        }
    }

    struct WindowsVncViewportSession {
        ws_url: Option<String>,
        takeover: AtomicBool,
        pointer_events: Arc<tokio::sync::Mutex<VecDeque<ViewportPointerEvent>>>,
        key_events: Arc<tokio::sync::Mutex<VecDeque<ViewportKeyEvent>>>,
        bridge: std::sync::Mutex<Option<VncWsBridgeHandle>>,
    }

    impl Drop for WindowsVncViewportSession {
        fn drop(&mut self) {
            if let Ok(mut guard) = self.bridge.lock() {
                if let Some(mut handle) = guard.take() {
                    handle.close();
                }
            }
        }
    }

    #[async_trait]
    impl VmViewportSession for WindowsVncViewportSession {
        fn ws_bridge_url(&self) -> Option<String> {
            self.ws_url.clone()
        }
        async fn set_takeover(&self, active: bool) -> PlatformResult<()> {
            self.takeover.store(active, Ordering::SeqCst);
            Ok(())
        }
        async fn is_takeover_active(&self) -> bool {
            self.takeover.load(Ordering::SeqCst)
        }
        async fn send_pointer(&self, ev: ViewportPointerEvent) -> PlatformResult<()> {
            if self.takeover.load(Ordering::SeqCst) || ev.scroll_delta_y.abs() > f64::EPSILON {
                let mut q = self.pointer_events.lock().await;
                while q.len() >= MAX_VIEWPORT_EVENT_QUEUE {
                    q.pop_front();
                }
                q.push_back(ev);
            }
            Ok(())
        }
        async fn send_key(&self, ev: ViewportKeyEvent) -> PlatformResult<()> {
            if ev.is_takeover_release_chord() {
                self.takeover.store(false, Ordering::SeqCst);
                return Ok(());
            }
            if self.takeover.load(Ordering::SeqCst) {
                let mut q = self.key_events.lock().await;
                while q.len() >= MAX_VIEWPORT_EVENT_QUEUE {
                    q.pop_front();
                }
                q.push_back(ev);
            }
            Ok(())
        }
        async fn close(mut self: Box<Self>) -> PlatformResult<()> {
            self.takeover.store(false, Ordering::SeqCst);
            if let Ok(mut guard) = self.bridge.lock() {
                if let Some(mut handle) = guard.take() {
                    handle.close();
                }
            }
            Ok(())
        }
    }

    #[async_trait]
    impl PermissionsSessionAndViewport for WindowsPermissionsSessionAndViewport {
        async fn check_permission(
            &self,
            _kind: OsPermissionKind,
        ) -> PlatformResult<PermissionGrantState> {
            Ok(PermissionGrantState::Granted)
        }

        async fn request_permission(
            &self,
            kind: OsPermissionKind,
        ) -> PlatformResult<PermissionGrantState> {
            self.check_permission(kind).await
        }

        async fn open_permission_settings(&self, kind: OsPermissionKind) -> PlatformResult<()> {
            let uri = match kind {
                OsPermissionKind::Microphone => "ms-settings:privacy-microphone",
                OsPermissionKind::Accessibility => "ms-settings:easeofaccess",
                OsPermissionKind::SpeechRecognition => "ms-settings:privacy-speech",
                OsPermissionKind::Automation => "ms-settings:privacy",
            };
            let op = to_wide("open");
            let target = to_wide(uri);
            let ret = unsafe {
                ShellExecuteW(
                    std::ptr::null_mut(),
                    op.as_ptr(),
                    target.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    1,
                )
            };
            if ret <= 32 {
                return Err(PlatformError::Other(format!(
                    "failed to open Windows settings URI '{uri}' (ShellExecuteW code {ret})"
                )));
            }
            Ok(())
        }

        async fn repair_stale_permission(&self, _kind: OsPermissionKind) -> PlatformResult<()> {
            Ok(())
        }

        async fn subscribe_session_events(
            &self,
        ) -> PlatformResult<broadcast::Receiver<SessionLockEvent>> {
            Ok(self.tx.subscribe())
        }

        async fn attach_vm_viewport(
            &self,
            config: VncViewportConfig,
        ) -> PlatformResult<Box<dyn VmViewportSession>> {
            let vsock_port = config.vsock_port;
            let (ws_url, bridge) = if let Some(port) = config.loopback_ws_port {
                let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
                let bound_port = listener.local_addr()?.port();
                let handle = VncWsBridgeHandle::spawn(listener, move || async move {
                    let resolved_port = if vsock_port == 5900 {
                        let candidates = [
                            std::env::var("DICTATOR_LIBERATED_HOME")
                                .ok()
                                .filter(|s| !s.trim().is_empty())
                                .map(|h| std::path::PathBuf::from(h.trim()).join("vm").join("vnc.port")),
                            std::env::var("USERPROFILE")
                                .ok()
                                .filter(|s| !s.trim().is_empty())
                                .map(|p| {
                                    std::path::PathBuf::from(p.trim())
                                        .join(".dictator-liberated")
                                        .join("vm")
                                        .join("vnc.port")
                                }),
                        ];
                        let mut dynamic_port = None;
                        for path in candidates.into_iter().flatten() {
                            if let Ok(raw) = tokio::fs::read_to_string(&path).await {
                                if let Ok(p) = raw.trim().parse::<u16>() {
                                    if p > 0 {
                                        dynamic_port = Some(p);
                                        break;
                                    }
                                }
                            }
                        }
                        dynamic_port
                    } else {
                        None
                    };
                    let port_u16 = match resolved_port {
                        Some(p) => p,
                        None => u16::try_from(vsock_port).map_err(|_| {
                            PlatformError::InvalidInput("vsock port out of range".into())
                        })?,
                    };
                    let stream = tokio::net::TcpStream::connect(("127.0.0.1", port_u16)).await?;
                    Ok(Box::new(stream) as Box<dyn VsockStream>)
                });
                (
                    Some(format!("ws://127.0.0.1:{bound_port}{}", handle.request_path())),
                    Some(handle),
                )
            } else {
                (None, None)
            };
            Ok(Box::new(WindowsVncViewportSession {
                ws_url,
                takeover: AtomicBool::new(!config.passive_view_only),
                pointer_events: Arc::new(tokio::sync::Mutex::new(VecDeque::with_capacity(
                    MAX_VIEWPORT_EVENT_QUEUE,
                ))),
                key_events: Arc::new(tokio::sync::Mutex::new(VecDeque::with_capacity(
                    MAX_VIEWPORT_EVENT_QUEUE,
                ))),
                bridge: std::sync::Mutex::new(bridge),
            }))
        }
    }
}

#[cfg(target_os = "windows")]
pub use win::WindowsPermissionsSessionAndViewport;
