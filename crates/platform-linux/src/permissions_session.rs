//! Contract 2.16: Linux permissions, settings deep-links, `systemd-logind` session lock/unlock watcher,
//! and VNC/RFB over vsock/loopback WebSocket interactive VM display viewport.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use dictator_liberated_platform_common::{
    OsPermissionKind, PermissionGrantState, PermissionsSessionAndViewport, PlatformError,
    PlatformResult, SessionLockEvent, ViewportKeyEvent, ViewportPointerEvent, VmViewportSession,
    VncViewportConfig, VncWsBridgeHandle, VsockStream, MAX_VIEWPORT_EVENT_QUEUE,
};
use tokio::sync::{broadcast, Mutex};
use zbus::export::futures_core::Stream;
use zbus::{Connection, Proxy};

const DBUS_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Default)]
struct CachedSessionConn {
    conn: Option<Connection>,
    generation: u64,
}

pub struct LinuxPermissionsSessionAndViewport {
    session_tx: broadcast::Sender<SessionLockEvent>,
    logind_started: AtomicBool,
    session_conn: Mutex<CachedSessionConn>,
}

impl Default for LinuxPermissionsSessionAndViewport {
    fn default() -> Self {
        Self::new()
    }
}

impl LinuxPermissionsSessionAndViewport {
    #[must_use]
    pub fn new() -> Self {
        let (session_tx, _) = broadcast::channel(32);
        Self {
            session_tx,
            logind_started: AtomicBool::new(false),
            session_conn: Mutex::new(CachedSessionConn::default()),
        }
    }

    fn is_transport_error(err: &zbus::Error) -> bool {
        matches!(
            err,
            zbus::Error::InputOutput(_) | zbus::Error::Connection(_, _) | zbus::Error::Handshake(_)
        )
    }

    async fn session_connection_with_dialer<F, Fut>(
        &self,
        dial: F,
    ) -> zbus::Result<(Connection, u64, bool)>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = zbus::Result<Connection>>,
    {
        let mut guard = self.session_conn.lock().await;
        if let Some(conn) = guard.conn.as_ref() {
            if !conn.is_closed() {
                return Ok((conn.clone(), guard.generation, true));
            }
            guard.conn = None;
        }
        let conn = dial().await?;
        guard.generation = guard.generation.wrapping_add(1);
        guard.conn = Some(conn.clone());
        Ok((conn, guard.generation, false))
    }

    async fn session_connection(&self) -> zbus::Result<(Connection, u64, bool)> {
        self.session_connection_with_dialer(|| async {
            tokio::time::timeout(DBUS_TIMEOUT, Connection::session())
                .await
                .map_err(|_| {
                    zbus::Error::InputOutput(
                        std::io::Error::new(
                            std::io::ErrorKind::TimedOut,
                            "D-Bus session connect timed out",
                        )
                        .into(),
                    )
                })?
        })
        .await
    }

    async fn invalidate_session_conn(&self, generation: u64) {
        let mut guard = self.session_conn.lock().await;
        if guard.generation == generation {
            guard.conn = None;
        }
    }

    fn find_in_path(bin: &str) -> Option<PathBuf> {
        let path_var = std::env::var_os("PATH")?;
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(bin);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        None
    }

    fn ensure_logind_listener(&self) {
        if self.logind_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let tx = self.session_tx.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let Ok(conn) = Connection::system().await else {
                    return;
                };
                let Ok(proxy) = Proxy::new(
                    &conn,
                    "org.freedesktop.login1",
                    "/org/freedesktop/login1/session/auto",
                    "org.freedesktop.login1.Session",
                )
                .await
                else {
                    return;
                };
                if let Ok(mut lock_stream) = proxy.receive_signal("Lock").await {
                    let tx_lock = tx.clone();
                    tokio::spawn(async move {
                        use std::pin::Pin;
                        use std::task::Context;
                        while std::future::poll_fn(|cx: &mut Context<'_>| {
                            Pin::new(&mut lock_stream).poll_next(cx)
                        })
                        .await
                        .is_some()
                        {
                            let _ = tx_lock.send(SessionLockEvent::Locked);
                        }
                    });
                }
                if let Ok(mut unlock_stream) = proxy.receive_signal("Unlock").await {
                    tokio::spawn(async move {
                        use std::pin::Pin;
                        use std::task::Context;
                        while std::future::poll_fn(|cx: &mut Context<'_>| {
                            Pin::new(&mut unlock_stream).poll_next(cx)
                        })
                        .await
                        .is_some()
                        {
                            let _ = tx.send(SessionLockEvent::Unlocked);
                        }
                    });
                }
            });
        }
    }
}

struct LinuxVncViewportSession {
    ws_url: Option<String>,
    takeover: AtomicBool,
    pointer_events: Arc<tokio::sync::Mutex<VecDeque<ViewportPointerEvent>>>,
    key_events: Arc<tokio::sync::Mutex<VecDeque<ViewportKeyEvent>>>,
    bridge: std::sync::Mutex<Option<VncWsBridgeHandle>>,
}

impl Drop for LinuxVncViewportSession {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.bridge.lock() {
            if let Some(mut handle) = guard.take() {
                handle.close();
            }
        }
    }
}

#[async_trait]
impl VmViewportSession for LinuxVncViewportSession {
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
impl PermissionsSessionAndViewport for LinuxPermissionsSessionAndViewport {
    async fn check_permission(
        &self,
        kind: OsPermissionKind,
    ) -> PlatformResult<PermissionGrantState> {
        match kind {
            OsPermissionKind::Microphone => {
                if std::path::Path::new("/dev/snd").exists()
                    || Self::find_in_path("pw-record").is_some()
                    || Self::find_in_path("parecord").is_some()
                {
                    Ok(PermissionGrantState::Granted)
                } else {
                    Ok(PermissionGrantState::Denied)
                }
            }
            OsPermissionKind::Accessibility => {
                if let Ok((conn, generation, from_cache)) = self.session_connection().await {
                    match tokio::time::timeout(
                        DBUS_TIMEOUT,
                        Proxy::new(&conn, "org.a11y.Bus", "/org/a11y/bus", "org.a11y.Bus"),
                    )
                    .await
                    {
                        Ok(Ok(_)) => return Ok(PermissionGrantState::Granted),
                        Err(_) => {
                            self.invalidate_session_conn(generation).await;
                        }
                        Ok(Err(err)) => {
                            if conn.is_closed() || Self::is_transport_error(&err) {
                                self.invalidate_session_conn(generation).await;
                                if from_cache {
                                    if let Ok((fresh_conn, fresh_gen, _)) =
                                        self.session_connection().await
                                    {
                                        match tokio::time::timeout(
                                            DBUS_TIMEOUT,
                                            Proxy::new(
                                                &fresh_conn,
                                                "org.a11y.Bus",
                                                "/org/a11y/bus",
                                                "org.a11y.Bus",
                                            ),
                                        )
                                        .await
                                        {
                                            Ok(Ok(_)) => return Ok(PermissionGrantState::Granted),
                                            Err(_) => {
                                                self.invalidate_session_conn(fresh_gen).await;
                                            }
                                            Ok(Err(fresh_err)) => {
                                                if fresh_conn.is_closed()
                                                    || Self::is_transport_error(&fresh_err)
                                                {
                                                    self.invalidate_session_conn(fresh_gen).await;
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                Ok(PermissionGrantState::NotDetermined)
            }
            OsPermissionKind::SpeechRecognition => Ok(PermissionGrantState::Granted),
            OsPermissionKind::Automation => {
                if std::env::var_os("DISPLAY").is_some()
                    || std::env::var_os("WAYLAND_DISPLAY").is_some()
                {
                    Ok(PermissionGrantState::Granted)
                } else {
                    Ok(PermissionGrantState::NotDetermined)
                }
            }
        }
    }

    async fn request_permission(
        &self,
        kind: OsPermissionKind,
    ) -> PlatformResult<PermissionGrantState> {
        self.check_permission(kind).await
    }

    async fn open_permission_settings(&self, kind: OsPermissionKind) -> PlatformResult<()> {
        let candidates: &[&[&str]] = match kind {
            OsPermissionKind::Microphone => &[
                &["gnome-control-center", "sound"],
                &["systemsettings", "kcm_pulseaudio"],
                &["pavucontrol"],
                &["pavucontrol-qt"],
                &["xfce4-settings-manager"],
            ],
            OsPermissionKind::Accessibility => &[
                &["gnome-control-center", "universal-access"],
                &["systemsettings", "kcm_access"],
                &["xfce4-accessibility-settings"],
                &["xfce4-settings-manager"],
            ],
            _ => &[
                &["gnome-control-center", "applications"],
                &["systemsettings"],
                &["xfce4-settings-manager"],
            ],
        };
        for cmd in candidates {
            if let Some((bin, args)) = cmd.split_first() {
                if let Some(path) = Self::find_in_path(bin) {
                    if let Ok(mut child) = std::process::Command::new(path)
                        .args(args)
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn()
                    {
                        std::thread::spawn(move || {
                            let _ = child.wait();
                        });
                        return Ok(());
                    }
                }
            }
        }
        Err(PlatformError::NotFound(
            "no supported desktop settings tool found or spawnable".into(),
        ))
    }

    async fn repair_stale_permission(&self, kind: OsPermissionKind) -> PlatformResult<()> {
        {
            let mut guard = self.session_conn.lock().await;
            guard.conn = None;
            guard.generation = guard.generation.wrapping_add(1);
        }
        let _ = self.check_permission(kind).await?;
        Ok(())
    }

    async fn subscribe_session_events(
        &self,
    ) -> PlatformResult<broadcast::Receiver<SessionLockEvent>> {
        self.ensure_logind_listener();
        Ok(self.session_tx.subscribe())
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
                let stream = crate::vm_qemu::connect_af_vsock(3, vsock_port).await?;
                Ok(Box::new(stream) as Box<dyn VsockStream>)
            });
            (
                Some(format!("ws://127.0.0.1:{bound_port}{}", handle.request_path())),
                Some(handle),
            )
        } else {
            (None, None)
        };
        Ok(Box::new(LinuxVncViewportSession {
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

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tokio::net::UnixStream;
    use zbus::connection::Builder;

    use super::*;

    async fn make_test_connection(seq: u128) -> (Connection, UnixStream) {
        let (client, server) = UnixStream::pair().expect("unix stream pair");
        let guid = format!("{seq:032x}");
        let conn = Builder::authenticated_socket(client, guid.as_str())
            .expect("authenticated socket builder")
            .build()
            .await
            .expect("build zbus connection");
        (conn, server)
    }

    #[tokio::test]
    async fn cached_session_connection_reuses_open_and_reconnects_when_closed() {
        let perms = LinuxPermissionsSessionAndViewport::new();
        let dial_count = Arc::new(AtomicUsize::new(0));
        let peers = Arc::new(Mutex::new(Vec::<UnixStream>::new()));

        let dial = || {
            let dial_count = Arc::clone(&dial_count);
            let peers = Arc::clone(&peers);
            async move {
                let seq = dial_count.fetch_add(1, Ordering::SeqCst) + 1;
                let (conn, peer) = make_test_connection(seq as u128).await;
                peers.lock().await.push(peer);
                Ok(conn)
            }
        };

        let (conn1, gen1, cached1) = perms.session_connection_with_dialer(dial).await.unwrap();
        assert!(!cached1);
        assert_eq!(gen1, 1);
        assert_eq!(dial_count.load(Ordering::SeqCst), 1);

        let (conn2, gen2, cached2) = perms.session_connection_with_dialer(dial).await.unwrap();
        assert!(cached2);
        assert_eq!(gen2, gen1);
        assert_eq!(dial_count.load(Ordering::SeqCst), 1);
        assert_eq!(conn1.server_guid(), conn2.server_guid());

        // Closing the cached connection forces a clean reconnect on the next call.
        conn1.close().await.unwrap();
        let (conn3, gen3, cached3) = perms.session_connection_with_dialer(dial).await.unwrap();
        assert!(!cached3);
        assert_eq!(gen3, 2);
        assert_eq!(dial_count.load(Ordering::SeqCst), 2);
        assert_ne!(conn2.server_guid(), conn3.server_guid());

        // Stale generation invalidation is ignored; current generation invalidates cleanly.
        perms.invalidate_session_conn(gen1).await;
        let (_conn4, gen4, cached4) = perms.session_connection_with_dialer(dial).await.unwrap();
        assert!(cached4);
        assert_eq!(gen4, gen3);
        assert_eq!(dial_count.load(Ordering::SeqCst), 2);

        perms.invalidate_session_conn(gen3).await;
        let (_conn5, gen5, cached5) = perms.session_connection_with_dialer(dial).await.unwrap();
        assert!(!cached5);
        assert_eq!(gen5, 3);
        assert_eq!(dial_count.load(Ordering::SeqCst), 3);
    }
}
