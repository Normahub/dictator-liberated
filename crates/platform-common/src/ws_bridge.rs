use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{watch, Mutex};
use tokio::task::JoinHandle;

use crate::error::PlatformResult;
use crate::vm::VsockStream;

pub const MAX_VIEWPORT_EVENT_QUEUE: usize = 1024;
const MAX_WS_HANDSHAKE_BYTES: usize = 16 * 1024;
const MAX_WS_FRAME_BYTES: usize = 16 * 1024 * 1024;
const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

fn sha1_digest(input: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(input.len() + 72);
    padded.extend_from_slice(input);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.chunks_exact(64) {
        let mut w = [0u32; 80];
        for (i, word) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999_u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1_u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC_u32),
                _ => (b ^ c ^ d, 0xCA62_C1D6_u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

#[must_use]
pub fn compute_websocket_accept(sec_websocket_key: &str) -> String {
    let mut combined = String::with_capacity(sec_websocket_key.trim().len() + WS_GUID.len());
    combined.push_str(sec_websocket_key.trim());
    combined.push_str(WS_GUID);
    let hash = sha1_digest(combined.as_bytes());
    base64_encode(&hash)
}

pub struct VncWsBridgeHandle {
    shutdown_tx: watch::Sender<bool>,
    task: Option<JoinHandle<()>>,
    request_path: Arc<str>,
}

impl VncWsBridgeHandle {
    pub fn spawn<F, Fut>(listener: TcpListener, connect_upstream: F) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = PlatformResult<Box<dyn VsockStream>>> + Send + 'static,
    {
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
        let connect_upstream = Arc::new(connect_upstream);
        let request_path: Arc<str> = format!("/vnc/{}", uuid::Uuid::new_v4().simple()).into();
        let listener_path = Arc::clone(&request_path);
        let task = tokio::spawn(async move {
            loop {
                if *shutdown_rx.borrow() {
                    break;
                }
                tokio::select! {
                    changed = shutdown_rx.changed() => {
                        if changed.is_err() || *shutdown_rx.borrow() {
                            break;
                        }
                    }
                    accepted = listener.accept() => {
                        match accepted {
                            Ok((stream, _peer)) => {
                                let connector = Arc::clone(&connect_upstream);
                                let client_shutdown = shutdown_rx.clone();
                                let request_path = Arc::clone(&listener_path);
                                tokio::spawn(async move {
                                    let _ = serve_ws_client(stream, connector, client_shutdown, request_path).await;
                                });
                            }
                            Err(_) => {
                                tokio::time::sleep(Duration::from_millis(50)).await;
                            }
                        }
                    }
                }
            }
        });
        Self {
            shutdown_tx,
            task: Some(task),
            request_path,
        }
    }

    pub fn request_path(&self) -> &str {
        &self.request_path
    }

    pub fn close(&mut self) {
        let _ = self.shutdown_tx.send(true);
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

impl Drop for VncWsBridgeHandle {
    fn drop(&mut self) {
        self.close();
    }
}

async fn write_ws_frame<W: tokio::io::AsyncWrite + Unpin>(
    writer: &mut W,
    opcode: u8,
    payload: &[u8],
) -> std::io::Result<()> {
    let mut header = Vec::with_capacity(10);
    header.push(0x80 | (opcode & 0x0F));
    let len = payload.len();
    if len <= 125 {
        header.push(len as u8);
    } else if len <= u16::MAX as usize {
        header.push(126);
        header.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        header.push(127);
        header.extend_from_slice(&(len as u64).to_be_bytes());
    }
    writer.write_all(&header).await?;
    writer.write_all(payload).await?;
    writer.flush().await
}

async fn read_ws_frame<R: tokio::io::AsyncRead + Unpin>(
    reader: &mut R,
) -> std::io::Result<Option<(u8, Vec<u8>)>> {
    let mut head = [0_u8; 2];
    match reader.read_exact(&mut head).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let opcode = head[0] & 0x0F;
    let masked = (head[1] & 0x80) != 0;
    let mut len = (head[1] & 0x7F) as u64;
    if len == 126 {
        let mut ext = [0_u8; 2];
        reader.read_exact(&mut ext).await?;
        len = u16::from_be_bytes(ext) as u64;
    } else if len == 127 {
        let mut ext = [0_u8; 8];
        reader.read_exact(&mut ext).await?;
        len = u64::from_be_bytes(ext);
    }
    if len > MAX_WS_FRAME_BYTES as u64 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "WebSocket frame exceeds 16 MiB limit",
        ));
    }
    let mask_key = if masked {
        let mut m = [0_u8; 4];
        reader.read_exact(&mut m).await?;
        Some(m)
    } else {
        None
    };
    let mut payload = vec![0_u8; len as usize];
    if !payload.is_empty() {
        reader.read_exact(&mut payload).await?;
        if let Some(mask) = mask_key {
            for (idx, b) in payload.iter_mut().enumerate() {
                *b ^= mask[idx & 3];
            }
        }
    }
    Ok(Some((opcode, payload)))
}

async fn serve_ws_client<F, Fut>(
    mut stream: TcpStream,
    connect_upstream: Arc<F>,
    mut shutdown_rx: watch::Receiver<bool>,
    request_path: Arc<str>,
) -> std::io::Result<()>
where
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: Future<Output = PlatformResult<Box<dyn VsockStream>>> + Send + 'static,
{
    let mut hdr_buf = Vec::new();
    let mut tmp = [0_u8; 2048];
    let hdr_end = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(pos) = hdr_buf.windows(4).position(|w| w == b"\r\n\r\n") {
                return Ok::<usize, std::io::Error>(pos);
            }
            if hdr_buf.len() >= MAX_WS_HANDSHAKE_BYTES {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "WebSocket handshake headers too large",
                ));
            }
            let n = stream.read(&mut tmp).await?;
            if n == 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "EOF during WebSocket handshake",
                ));
            }
            hdr_buf.extend_from_slice(&tmp[..n]);
        }
    })
    .await
    .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "handshake timeout"))??;

    let hdr_str = std::str::from_utf8(&hdr_buf[..hdr_end])
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let mut lines = hdr_str.split("\r\n");
    let req_line = lines.next().unwrap_or("");
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    if !method.eq_ignore_ascii_case("GET") || target != request_path.as_ref() {
        let _ = stream
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
        return Ok(());
    }

    let mut ws_key: Option<String> = None;
    let mut wants_binary_proto = false;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("sec-websocket-key") {
                ws_key = Some(v.trim().to_string());
            } else if k.trim().eq_ignore_ascii_case("sec-websocket-protocol")
                && v.split(',').any(|p| p.trim().eq_ignore_ascii_case("binary"))
            {
                wants_binary_proto = true;
            }
        }
    }

    let Some(key) = ws_key else {
        let _ = stream
            .write_all(
                b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .await;
        return Ok(());
    };

    let upstream = match connect_upstream().await {
        Ok(u) => u,
        Err(err) => {
            let msg = format!("upstream vsock unavailable: {err}");
            let resp = format!(
                "HTTP/1.1 502 Bad Gateway\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{msg}",
                msg.len()
            );
            let _ = stream.write_all(resp.as_bytes()).await;
            return Ok(());
        }
    };

    let accept = compute_websocket_accept(&key);
    let proto_hdr = if wants_binary_proto {
        "Sec-WebSocket-Protocol: binary\r\n"
    } else {
        ""
    };
    let upgrade = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n{proto_hdr}\r\n"
    );
    stream.write_all(upgrade.as_bytes()).await?;
    stream.flush().await?;

    let extra_client_bytes = hdr_buf[hdr_end + 4..].to_vec();
    let (ws_read, ws_write) = tokio::io::split(stream);
    let ws_writer = Arc::new(Mutex::new(ws_write));
    let (mut up_read, mut up_write) = tokio::io::split(upstream);

    let ws_writer_c2u = Arc::clone(&ws_writer);
    let mut c2u_reader = tokio::io::AsyncReadExt::chain(std::io::Cursor::new(extra_client_bytes), ws_read);
    let c2u = tokio::spawn(async move {
        loop {
            match read_ws_frame(&mut c2u_reader).await {
                Ok(Some((0x01 | 0x02 | 0x00, payload))) => {
                    if !payload.is_empty() && up_write.write_all(&payload).await.is_err() {
                        break;
                    }
                }
                Ok(Some((0x09, payload))) => {
                    let mut w = ws_writer_c2u.lock().await;
                    if write_ws_frame(&mut *w, 0x0A, &payload).await.is_err() {
                        break;
                    }
                }
                Ok(Some((0x08, _))) | Ok(None) | Err(_) => {
                    let mut w = ws_writer_c2u.lock().await;
                    let _ = write_ws_frame(&mut *w, 0x08, &[]).await;
                    break;
                }
                Ok(Some(_)) => {}
            }
        }
        let _ = up_write.shutdown().await;
    });

    let ws_writer_u2c = Arc::clone(&ws_writer);
    let u2c = tokio::spawn(async move {
        let mut buf = vec![0_u8; 65536];
        loop {
            match up_read.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let mut w = ws_writer_u2c.lock().await;
                    if write_ws_frame(&mut *w, 0x02, &buf[..n]).await.is_err() {
                        break;
                    }
                }
            }
        }
        let mut w = ws_writer_u2c.lock().await;
        let _ = write_ws_frame(&mut *w, 0x08, &[]).await;
        let _ = w.shutdown().await;
    });

    let mut c2u = c2u;
    let mut u2c = u2c;
    tokio::select! {
        _ = &mut c2u => {
            u2c.abort();
        }
        _ = &mut u2c => {
            c2u.abort();
        }
        _ = shutdown_rx.changed() => {
            c2u.abort();
            u2c.abort();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::duplex;

    #[test]
    fn websocket_accept_matches_rfc6455_vector() {
        assert_eq!(
            compute_websocket_accept("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    #[tokio::test]
    async fn vnc_ws_bridge_upgrades_and_relays_binary_rfb_frames() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let (mock_upstream_client, mut mock_vnc_server) = duplex(4096);
        let upstream_slot = Arc::new(Mutex::new(Some(
            Box::new(mock_upstream_client) as Box<dyn VsockStream>
        )));
        let upstream_slot_clone = Arc::clone(&upstream_slot);

        let mut bridge = VncWsBridgeHandle::spawn(listener, move || {
            let slot = Arc::clone(&upstream_slot_clone);
            async move {
                slot.lock()
                    .await
                    .take()
                    .ok_or_else(|| crate::error::PlatformError::Other("no mock stream".into()))
            }
        });

        let server_task = tokio::spawn(async move {
            mock_vnc_server.write_all(b"RFB 003.008\n").await.unwrap();
            let mut got = [0_u8; 4];
            mock_vnc_server.read_exact(&mut got).await.unwrap();
            assert_eq!(&got, b"PING");
        });

        let mut unauthorized = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        unauthorized.write_all(b"GET /vnc HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").await.unwrap();
        let mut rejection = String::new();
        unauthorized.read_to_string(&mut rejection).await.unwrap();
        assert!(rejection.starts_with("HTTP/1.1 404"));
        assert!(upstream_slot.lock().await.is_some());

        let mut client = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let handshake = format!(
            "GET {} HTTP/1.1\r\nHost: 127.0.0.1\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Protocol: binary\r\n\r\n",
            bridge.request_path(),
        );
        client
            .write_all(handshake.as_bytes())
            .await
            .unwrap();

        let mut resp_buf = Vec::new();
        let mut tmp = [0_u8; 1024];
        let hdr_end = loop {
            if let Some(pos) = resp_buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos;
            }
            let n = client.read(&mut tmp).await.unwrap();
            assert!(n > 0);
            resp_buf.extend_from_slice(&tmp[..n]);
        };
        let hdr = std::str::from_utf8(&resp_buf[..hdr_end]).unwrap();
        assert!(hdr.starts_with("HTTP/1.1 101 Switching Protocols"));
        assert!(hdr.contains("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="));

        // Read first server->client binary frame containing RFB banner
        let extra = resp_buf[hdr_end + 4..].to_vec();
        let mut frame_reader = std::io::Cursor::new(extra).chain(&mut client);
        let (opcode, payload) = read_ws_frame(&mut frame_reader).await.unwrap().unwrap();
        assert_eq!(opcode, 0x02);
        assert_eq!(payload, b"RFB 003.008\n");

        // Send masked client->server binary frame
        let mask = [0x11_u8, 0x22, 0x33, 0x44];
        let mut msg = vec![0x82, 0x84];
        msg.extend_from_slice(&mask);
        for (i, b) in b"PING".iter().enumerate() {
            msg.push(b ^ mask[i & 3]);
        }
        client.write_all(&msg).await.unwrap();
        client.flush().await.unwrap();

        server_task.await.unwrap();
        bridge.close();
    }
}
