#!/usr/bin/env python3
"""Guest TCP Egress Relay (:3129) and DNS Proxy (:5353).

- TCP Relay (:3129): Recovers SO_ORIGINAL_DST, peeks up to 16,389 bytes over 3s for TLS SNI
  or HTTP Host header, extracts peer PID via SO_PEERCRED, inspects cgroup taint window +
  read-only git helpers, blocks non-public/internal/metadata/QEMU-host IPs before querying,
  sends `POST /harness/egress` with `{"host", "dst_ip", "resolved_ips", "kind", ...}` over
  AF_VSOCK CID 2 from reserved port 512..=1023, and forwards or rejects.
- DNS Proxy (:5353): Validates single-question ASCII DNS queries, blocks internal/metadata
  hostnames, checks host egress endpoint (`POST /harness/egress`, 3s timeout; returns DNS
  REFUSED on denial), inspects returned A/AAAA records for ANY non-public/private/link-local/
  metadata/QEMU-host/mapped/ULA IP BEFORE caching or returning to client, and caches up to
  20,000 public IPv4-to-hostname mappings.
"""

from __future__ import annotations

import ipaddress
import json
import os
import socket
import struct
import threading
import time
from collections import OrderedDict
from pathlib import Path
from typing import Any, Callable

TCP_RELAY_PORT = int(os.environ.get("DICTATOR_LIBERATED_TCP_RELAY_PORT", "3129"))
DNS_PROXY_PORT = int(os.environ.get("DICTATOR_LIBERATED_DNS_PROXY_PORT", "5353"))
SO_ORIGINAL_DST = 80
SO_PEERCRED = getattr(socket, "SO_PEERCRED", 17)
PEEK_MAX_BYTES = 16_389
PEEK_TIMEOUT_SECS = 3.0
DNS_QUERY_TIMEOUT_SECS = 3.0
DNS_CACHE_MAX_ENTRIES = 20_000
RESERVED_PORT_MIN = 512
RESERVED_PORT_MAX = 1023
AF_VSOCK = 40
VMADDR_CID_HOST = 2
HOST_PROXY_PORT = int(os.environ.get("DICTATOR_LIBERATED_HOST_PROXY_PORT", "8080"))
UPSTREAM_DNS = os.environ.get("DICTATOR_LIBERATED_UPSTREAM_DNS", "10.0.2.3")
SLIRP_TOKEN_PREFIX = "dictator-tok:"
SLIRP_AUTH_PREFIX = "DICTATOR-SLIRP-AUTH "
DEFAULT_SLIRP_TOKEN_FILE = "/run/dictator-liberated-host-proxy.token"
TCP_MAX_WORKERS = 256
DNS_MAX_WORKERS = 128

_CGNAT_NET = ipaddress.IPv4Network("100.64.0.0/10")
_IETF_NET = ipaddress.IPv4Network("192.0.0.0/24")
_BENCH_NET = ipaddress.IPv4Network("198.18.0.0/15")
_DOC_V4_NETS = (
    ipaddress.IPv4Network("192.0.2.0/24"),
    ipaddress.IPv4Network("198.51.100.0/24"),
    ipaddress.IPv4Network("203.0.113.0/24"),
)
_THIS_NET_V4 = ipaddress.IPv4Network("0.0.0.0/8")
_ULA_V6 = ipaddress.IPv6Network("fc00::/7")
_LL_V6 = ipaddress.IPv6Network("fe80::/10")
_DOC_V6 = ipaddress.IPv6Network("2001:db8::/32")
_NAT64_V6 = ipaddress.IPv6Network("64:ff9b::/96")
_V4_COMPAT_V6 = ipaddress.IPv6Network("::/96")
_V4_TRANSLATED_V6 = ipaddress.IPv6Network("::ffff:0:0:0/96")


class BoundedDnsHostCache:
    """Thread-safe bounded 20,000-entry IPv4-to-hostname cache."""

    def __init__(self, max_entries: int = DNS_CACHE_MAX_ENTRIES) -> None:
        self._lock = threading.Lock()
        self._max = max_entries
        self._cache: OrderedDict[str, str] = OrderedDict()

    def put(self, ipv4: str, hostname: str) -> None:
        if is_blocked_egress_ip(ipv4):
            return
        with self._lock:
            if ipv4 in self._cache:
                self._cache.move_to_end(ipv4)
            self._cache[ipv4] = hostname
            while len(self._cache) > self._max:
                self._cache.popitem(last=False)

    def get(self, ipv4: str) -> str | None:
        with self._lock:
            val = self._cache.get(ipv4)
            if val is not None:
                self._cache.move_to_end(ipv4)
            return val

    def __len__(self) -> int:
        with self._lock:
            return len(self._cache)


DNS_IP_CACHE = BoundedDnsHostCache()


def _is_blocked_ipv4(v4: ipaddress.IPv4Address) -> bool:
    return (
        v4.is_loopback
        or v4.is_private
        or v4.is_link_local
        or v4.is_multicast
        or v4.is_unspecified
        or v4.is_reserved
        or v4 in _THIS_NET_V4
        or v4 in _CGNAT_NET
        or v4 in _IETF_NET
        or v4 in _BENCH_NET
        or any(v4 in net for net in _DOC_V4_NETS)
        or int(v4) >= 0xF000_0000
    )


def is_blocked_egress_ip(ip_str: str) -> bool:
    """Returns True for loopback, RFC1918, QEMU host (10.0.2.2), link-local/metadata (169.254.169.254),
    CGNAT, documentation, NAT64, IPv6 ULA/link-local/mapped/compat/translated, multicast, or invalid IPs."""
    cleaned = ip_str.strip().strip("[]").split("%", 1)[0]
    try:
        addr = ipaddress.ip_address(cleaned)
    except ValueError:
        return True

    if isinstance(addr, ipaddress.IPv4Address):
        return _is_blocked_ipv4(addr)

    if addr.ipv4_mapped is not None:
        return _is_blocked_ipv4(addr.ipv4_mapped)
    if addr in _V4_COMPAT_V6 or addr in _V4_TRANSLATED_V6:
        low32 = int(addr) & 0xFFFF_FFFF
        return _is_blocked_ipv4(ipaddress.IPv4Address(low32))

    return (
        addr.is_loopback
        or addr.is_unspecified
        or addr.is_multicast
        or addr.is_link_local
        or addr.is_private
        or addr in _ULA_V6
        or addr in _LL_V6
        or addr in _DOC_V6
        or addr in _NAT64_V6
    )


def is_blocked_egress_host(host: str) -> bool:
    cleaned = host.strip().strip("[]").rstrip(".").lower()
    if not cleaned:
        return True
    if (
        cleaned == "localhost"
        or cleaned.endswith(".localhost")
        or cleaned.endswith(".local")
        or cleaned.endswith(".internal")
        or cleaned == "metadata.google.internal"
    ):
        return True
    try:
        ipaddress.ip_address(cleaned.split("%", 1)[0])
        return is_blocked_egress_ip(cleaned)
    except ValueError:
        return False


def is_loopback_ip(ip_str: str) -> bool:
    try:
        return ipaddress.ip_address(ip_str).is_loopback
    except ValueError:
        return False


def parse_tls_sni(data: bytes) -> str | None:
    """Extracts TLS SNI hostname from an initial ClientHello record."""
    if len(data) < 5 or data[0] != 0x16:
        return None
    record_len = int.from_bytes(data[3:5], "big")
    pos = 5
    end = min(len(data), 5 + record_len)
    if pos + 4 > end or data[pos] != 0x01:
        return None
    pos += 4
    if pos + 34 > end:
        return None
    pos += 34
    if pos >= end:
        return None
    sid_len = data[pos]
    pos += 1 + sid_len
    if pos + 2 > end:
        return None
    cs_len = int.from_bytes(data[pos : pos + 2], "big")
    pos += 2 + cs_len
    if pos >= end:
        return None
    comp_len = data[pos]
    pos += 1 + comp_len
    if pos + 2 > end:
        return None
    ext_len = int.from_bytes(data[pos : pos + 2], "big")
    pos += 2
    ext_end = min(end, pos + ext_len)
    while pos + 4 <= ext_end:
        ext_type = int.from_bytes(data[pos : pos + 2], "big")
        size = int.from_bytes(data[pos + 2 : pos + 4], "big")
        pos += 4
        if pos + size > ext_end:
            break
        if ext_type == 0x0000 and size >= 5:
            list_len = int.from_bytes(data[pos : pos + 2], "big")
            cur = pos + 2
            list_end = min(pos + 2 + list_len, pos + size)
            while cur + 3 <= list_end:
                name_type = data[cur]
                name_len = int.from_bytes(data[cur + 1 : cur + 3], "big")
                cur += 3
                if cur + name_len > list_end:
                    break
                if name_type == 0:
                    return data[cur : cur + name_len].decode("ascii", errors="ignore").lower()
                cur += name_len
        pos += size
    return None


def parse_http_host(data: bytes) -> str | None:
    """Extracts HTTP/1.x Host header from peeked initial request bytes."""
    try:
        head = data.split(b"\r\n\r\n", 1)[0].decode("ascii", errors="ignore")
    except Exception:
        return None
    for line in head.splitlines()[1:]:
        if line.lower().startswith("host:"):
            host = line.split(":", 1)[1].strip()
            if host.startswith("[") and "]" in host:
                return host[1 : host.index("]")].lower()
            return host.split(":", 1)[0].lower()
    return None


def parse_single_dns_question(packet: bytes) -> tuple[int, str, int, int] | None:
    """Validates a single-question ASCII DNS packet -> (txid, qname, qtype, qclass)."""
    if len(packet) < 12:
        return None
    txid, flags, qdcount, _ancount, _nscount, _arcount = struct.unpack("!HHHHHH", packet[:12])
    if (flags & 0x8000) != 0 or qdcount != 1:
        return None
    labels: list[str] = []
    pos = 12
    while pos < len(packet):
        length = packet[pos]
        pos += 1
        if length == 0:
            break
        if length > 63 or pos + length > len(packet):
            return None
        label_bytes = packet[pos : pos + length]
        if not all(33 <= b <= 126 for b in label_bytes):
            return None
        labels.append(label_bytes.decode("ascii"))
        pos += length
    if not labels or pos + 4 > len(packet):
        return None
    qtype, qclass = struct.unpack("!HH", packet[pos : pos + 4])
    return txid, ".".join(labels).lower(), qtype, qclass


def build_dns_refused(packet: bytes) -> bytes:
    if len(packet) < 12:
        return b""
    txid = packet[:2]
    req_flags = struct.unpack("!H", packet[2:4])[0]
    rd = req_flags & 0x0100
    resp_flags = 0x8000 | rd | 0x0005  # QR=1, RCODE=5 (REFUSED)
    return txid + struct.pack("!HHHHH", resp_flags, 1, 0, 0, 0) + packet[12:]


def extract_ip_records_from_dns_response(response: bytes) -> tuple[list[str], list[str]]:
    """Extracts (ipv4_a_records, ipv6_aaaa_records) from a DNS response packet."""
    if len(response) < 12:
        return [], []
    qdcount, ancount = struct.unpack("!HH", response[4:8])
    pos = 12

    def skip_name(p: int) -> int:
        seen = 0
        while p < len(response) and seen < 256:
            l = response[p]
            if l == 0:
                return p + 1
            if (l & 0xC0) == 0xC0:
                return p + 2
            p += 1 + l
            seen += 1
        return len(response)

    for _ in range(qdcount):
        pos = skip_name(pos) + 4
    v4_ips: list[str] = []
    v6_ips: list[str] = []
    for _ in range(ancount):
        if pos >= len(response):
            break
        pos = skip_name(pos)
        if pos + 10 > len(response):
            break
        rtype, _rclass, _ttl, rdlen = struct.unpack("!HHIH", response[pos : pos + 10])
        pos += 10
        if rtype == 1 and rdlen == 4 and pos + 4 <= len(response):
            v4_ips.append(socket.inet_ntoa(response[pos : pos + 4]))
        elif rtype == 28 and rdlen == 16 and pos + 16 <= len(response):
            v6_ips.append(socket.inet_ntop(socket.AF_INET6, response[pos : pos + 16]))
        pos += rdlen
    return v4_ips, v6_ips


def extract_a_records_from_dns_response(response: bytes) -> list[str]:
    v4_ips, _ = extract_ip_records_from_dns_response(response)
    return v4_ips


def extract_peer_pid(sock: socket.socket) -> int | None:
    """Extracts originating peer PID via SO_PEERCRED when supported by the socket."""
    try:
        raw = sock.getsockopt(socket.SOL_SOCKET, SO_PEERCRED, struct.calcsize("3i"))
        pid, _uid, _gid = struct.unpack("3i", raw)
        if pid > 0:
            return pid
    except OSError:
        pass
    return None


def _bind_reserved_port(sock: socket.socket, bind_fn: Any) -> bool:
    for port in range(RESERVED_PORT_MIN, RESERVED_PORT_MAX + 1):
        try:
            bind_fn(port)
            return True
        except OSError:
            continue
    return False


def _parse_hex_token(raw: str) -> str | None:
    cleaned = raw.strip()
    if cleaned.startswith(SLIRP_TOKEN_PREFIX):
        cleaned = cleaned[len(SLIRP_TOKEN_PREFIX) :].strip()
    if len(cleaned) == 64 and all(c in "0123456789abcdefABCDEF" for c in cleaned):
        return cleaned.lower()
    return None


def _discover_slirp_proxy_token() -> str | None:
    env_tok = os.environ.get("DICTATOR_LIBERATED_SLIRP_PROXY_TOKEN", "")
    parsed = _parse_hex_token(env_tok)
    if parsed is not None:
        return parsed
    token_file = os.environ.get("DICTATOR_LIBERATED_SLIRP_PROXY_TOKEN_FILE", DEFAULT_SLIRP_TOKEN_FILE)
    try:
        with open(token_file, "r", encoding="utf-8") as fh:
            return _parse_hex_token(fh.read())
    except OSError:
        return None


def _open_privileged_host_socket(allow_loopback_dev: bool | None = None) -> socket.socket:
    """Connects to host proxy over AF_VSOCK from a reserved privileged port (512..=1023)."""
    if allow_loopback_dev is None:
        allow_loopback_dev = os.environ.get("DICTATOR_LIBERATED_ALLOW_LOOPBACK_PROXY_DEV") == "1"

    # Windows QEMU identifies its private host proxy via SMBIOS and the
    # host checks that TCP connections originate from the QEMU process.
    proxy_port = ""
    try:
        with open("/sys/class/dmi/id/product_version", encoding="utf-8") as product_version:
            raw = product_version.read().strip()
        if raw.startswith("dictator-proxy:"):
            proxy_port = raw.split(":", 1)[1].strip()
    except OSError:
        proxy_port = ""
    if proxy_port.isascii() and proxy_port.isdigit() and 1 <= int(proxy_port) <= 65535:
        slirp_host = os.environ.get("DICTATOR_LIBERATED_SLIRP_HOST", "10.0.2.2")
        sock = socket.create_connection((slirp_host, int(proxy_port)), DNS_QUERY_TIMEOUT_SECS)
        try:
            token = _discover_slirp_proxy_token()
            if token is not None:
                sock.sendall(f"{SLIRP_AUTH_PREFIX}{token}\n".encode("ascii"))
            return sock
        except OSError:
            try:
                sock.close()
            except OSError:
                pass
            raise

    try:
        sock = socket.socket(AF_VSOCK, socket.SOCK_STREAM)
    except OSError as vsock_err:
        if not allow_loopback_dev:
            raise PermissionError(
                f"AF_VSOCK unavailable and loopback fallback disabled: {vsock_err}"
            ) from vsock_err
    else:
        try:
            sock.settimeout(DNS_QUERY_TIMEOUT_SECS)
            if not _bind_reserved_port(sock, lambda p: sock.bind((0xFFFFFFFF, p))):
                raise PermissionError("failed to bind privileged vsock source port 512..=1023")
            sock.connect((VMADDR_CID_HOST, HOST_PROXY_PORT))
            return sock
        except OSError as vsock_conn_err:
            sock.close()
            if not allow_loopback_dev:
                raise PermissionError(
                    f"AF_VSOCK privileged connect failed and loopback fallback disabled: {vsock_conn_err}"
                ) from vsock_conn_err

    loop_sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    try:
        loop_sock.settimeout(DNS_QUERY_TIMEOUT_SECS)
        bound = _bind_reserved_port(loop_sock, lambda p: loop_sock.bind(("127.0.0.1", p)))
        if not bound and os.environ.get("DICTATOR_LIBERATED_DEV_ALLOW_UNPRIVILEGED_PORT") != "1":
            raise PermissionError("failed to bind privileged loopback source port 512..=1023")
        loop_sock.connect(("127.0.0.1", HOST_PROXY_PORT))
        return loop_sock
    except Exception:
        loop_sock.close()
        raise


def query_host_egress_policy(
    payload: dict[str, Any],
    allow_loopback_dev: bool | None = None,
) -> bool:
    """Queries `POST /harness/egress` on HostHttpProxy and reads `resp['allow']`."""
    body = json.dumps(payload).encode("utf-8")
    req = (
        f"POST /harness/egress HTTP/1.1\r\n"
        f"Host: 127.0.0.1:{HOST_PROXY_PORT}\r\n"
        f"Content-Type: application/json\r\n"
        f"Content-Length: {len(body)}\r\n"
        f"Connection: close\r\n\r\n"
    ).encode("ascii") + body

    try:
        with _open_privileged_host_socket(allow_loopback_dev=allow_loopback_dev) as sock:
            sock.sendall(req)
            chunks: list[bytes] = []
            while True:
                chunk = sock.recv(4096)
                if not chunk:
                    break
                chunks.append(chunk)
        raw = b"".join(chunks)
        head, _, body_bytes = raw.partition(b"\r\n\r\n")
        status_line = head.split(b"\r\n", 1)[0]
        if b" 200 " not in status_line:
            return False
        resp = json.loads(body_bytes.decode("utf-8"))
        return bool(resp.get("allow", False))
    except Exception:
        return False


def _inspect_pid_cgroup_and_git(pid: int | None) -> tuple[str, bool]:
    if not pid:
        return ("", False)
    cgroup_text = ""
    is_readonly_git = False
    try:
        cgroup_text = Path(f"/proc/{pid}/cgroup").read_text(encoding="utf-8", errors="ignore").strip()
    except OSError:
        pass
    try:
        cmdline = (
            Path(f"/proc/{pid}/cmdline")
            .read_bytes()
            .replace(b"\x00", b" ")
            .decode("utf-8", errors="ignore")
        )
        parts = cmdline.split()
        if parts and Path(parts[0]).name == "git":
            is_readonly_git = any(sub in parts[1:3] for sub in ("fetch", "clone", "pull", "ls-remote"))
    except OSError:
        pass
    return (cgroup_text, is_readonly_git)


def authorize_and_build_tcp_payload(
    dst_ip: str,
    dst_port: int,
    hostname: str,
    peer_pid: int | None,
) -> dict[str, Any] | None:
    """Validates SSRF bounds on `dst_ip` + `hostname` and builds the `/harness/egress` payload."""
    if is_blocked_egress_ip(dst_ip) or is_blocked_egress_host(hostname):
        return None
    cgroup_window, is_ro_git = _inspect_pid_cgroup_and_git(peer_pid)
    return {
        "kind": "tcp",
        "host": hostname,
        "dst_ip": dst_ip,
        "resolved_ips": [dst_ip],
        "dst_port": dst_port,
        "peer_pid": peer_pid,
        "cgroup_window": cgroup_window,
        "readonly_git": is_ro_git,
    }


def _handle_tcp_client(client: socket.socket) -> None:
    upstream: socket.socket | None = None
    try:
        raw_dst = client.getsockopt(socket.SOL_IP, SO_ORIGINAL_DST, 16)
        _fam, port_be = struct.unpack("!HH", raw_dst[:4])
        dst_ip = socket.inet_ntoa(raw_dst[4:8])
        dst_port = port_be

        if is_blocked_egress_ip(dst_ip):
            return

        peer_pid = extract_peer_pid(client)
        client.settimeout(PEEK_TIMEOUT_SECS)
        peeked = client.recv(PEEK_MAX_BYTES, socket.MSG_PEEK)
        sni = parse_tls_sni(peeked)
        http_host = parse_http_host(peeked) if sni is None else None
        hostname = sni or http_host or DNS_IP_CACHE.get(dst_ip) or dst_ip

        payload = authorize_and_build_tcp_payload(dst_ip, dst_port, hostname, peer_pid)
        if payload is None or not query_host_egress_policy(payload):
            return

        upstream = socket.create_connection((dst_ip, dst_port), timeout=15.0)
        client.settimeout(None)
        upstream.settimeout(None)

        def pump(src: socket.socket, dst: socket.socket) -> None:
            try:
                while True:
                    buf = src.recv(16384)
                    if not buf:
                        break
                    dst.sendall(buf)
            except OSError:
                pass
            finally:
                try:
                    dst.shutdown(socket.SHUT_WR)
                except OSError:
                    pass

        t1 = threading.Thread(target=pump, args=(client, upstream), daemon=True)
        t2 = threading.Thread(target=pump, args=(upstream, client), daemon=True)
        t1.start()
        t2.start()
        t1.join()
        t2.join()
    except OSError:
        pass
    finally:
        for sock in (upstream, client):
            if sock is not None:
                try:
                    sock.close()
                except OSError:
                    pass


def process_dns_packet(
    pkt: bytes,
    policy_fn: Callable[[dict[str, Any]], bool] = query_host_egress_policy,
    upstream_fn: Callable[[bytes], bytes] | None = None,
    cache: BoundedDnsHostCache = DNS_IP_CACHE,
) -> bytes:
    """Processes a single DNS query with SSRF validation on both query hostname and returned IPs."""
    parsed = parse_single_dns_question(pkt)
    if parsed is None:
        return build_dns_refused(pkt)
    _txid, qname, _qtype, _qclass = parsed
    if is_blocked_egress_host(qname):
        return build_dns_refused(pkt)
    if not policy_fn({"kind": "dns", "host": qname}):
        return build_dns_refused(pkt)

    try:
        if upstream_fn is not None:
            resp = upstream_fn(pkt)
        else:
            with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as up:
                up.settimeout(DNS_QUERY_TIMEOUT_SECS)
                up.sendto(pkt, (UPSTREAM_DNS, 53))
                resp, _ = up.recvfrom(4096)
    except OSError:
        return build_dns_refused(pkt)

    v4_ips, v6_ips = extract_ip_records_from_dns_response(resp)
    for ip_str in (*v4_ips, *v6_ips):
        if is_blocked_egress_ip(ip_str):
            return build_dns_refused(pkt)

    for ipv4 in v4_ips:
        cache.put(ipv4, qname)
    return resp


def serve_tcp_relay() -> None:
    srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind(("127.0.0.1", TCP_RELAY_PORT))
    srv.listen(128)
    sem = threading.Semaphore(TCP_MAX_WORKERS)
    while True:
        conn, _ = srv.accept()
        sem.acquire()

        def handle_tcp(c: socket.socket = conn) -> None:
            try:
                _handle_tcp_client(c)
            finally:
                sem.release()

        try:
            threading.Thread(target=handle_tcp, daemon=True).start()
        except Exception:
            sem.release()
            try:
                conn.close()
            except OSError:
                pass


def serve_dns_proxy() -> None:
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.bind(("127.0.0.1", DNS_PROXY_PORT))
    sem = threading.Semaphore(DNS_MAX_WORKERS)
    while True:
        packet, addr = sock.recvfrom(4096)
        sem.acquire()

        def handle(pkt: bytes = packet, client_addr: tuple[str, int] = addr) -> None:
            try:
                resp = process_dns_packet(pkt)
                if resp:
                    sock.sendto(resp, client_addr)
            except OSError:
                pass
            finally:
                sem.release()

        try:
            threading.Thread(target=handle, daemon=True).start()
        except Exception:
            sem.release()


def main() -> int:
    t_tcp = threading.Thread(target=serve_tcp_relay, daemon=True)
    t_dns = threading.Thread(target=serve_dns_proxy, daemon=True)
    t_tcp.start()
    t_dns.start()
    while True:
        time.sleep(60)


if __name__ == "__main__":
    raise SystemExit(main())
