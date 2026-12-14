#!/usr/bin/env python3
"""TCP-to-AF_VSOCK/SLIRP bridge with privileged AF_VSOCK ports and per-boot SLIRP auth."""

from __future__ import annotations

import argparse
import errno
import os
import signal
import socket
import sys
import threading

VMADDR_CID_ANY = getattr(socket, "VMADDR_CID_ANY", 0xFFFFFFFF)
PRIV_PORT_START = 512
PRIV_PORT_END = 1023
PRIV_PORT_COUNT = PRIV_PORT_END - PRIV_PORT_START + 1
SLIRP_TOKEN_PREFIX = "dictator-tok:"
SLIRP_AUTH_PREFIX = "DICTATOR-SLIRP-AUTH "
DEFAULT_SLIRP_TOKEN_FILE = "/run/dictator-liberated-host-proxy.token"

_port_lock = threading.Lock()
_port_offset = 0


def _next_port_offset() -> int:
    global _port_offset
    with _port_lock:
        offset = _port_offset
        _port_offset = (offset + 1) % PRIV_PORT_COUNT
        return offset


def _discover_slirp_proxy_port(default_port: int) -> int:
    env_port = os.environ.get("DICTATOR_LIBERATED_SLIRP_PROXY_PORT", "").strip()
    if env_port.isdigit():
        p = int(env_port)
        if 1 <= p <= 65535:
            return p
    try:
        with open("/sys/class/dmi/id/product_version", "r", encoding="utf-8") as fh:
            raw = fh.read().strip()
        if raw.startswith("dictator-proxy:"):
            p = int(raw.split(":", 1)[1].strip())
            if 1 <= p <= 65535:
                return p
    except Exception:
        pass
    return default_port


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


_BIND_RETRY_ERRNOS = (errno.EADDRINUSE, errno.EACCES, errno.EADDRNOTAVAIL)
MAX_CLIENT_WORKERS = 256


def _connect_privileged_vsock(vsock_cid: int, vsock_port: int) -> socket.socket:
    start_offset = _next_port_offset()
    last_err: OSError | None = None
    for idx in range(PRIV_PORT_COUNT):
        src_port = PRIV_PORT_START + ((start_offset + idx) % PRIV_PORT_COUNT)
        sock = socket.socket(socket.AF_VSOCK, socket.SOCK_STREAM)
        try:
            try:
                sock.bind((VMADDR_CID_ANY, src_port))
            except OSError as exc:
                last_err = exc
                try:
                    sock.close()
                except OSError:
                    pass
                if exc.errno in _BIND_RETRY_ERRNOS:
                    continue
                raise
            sock.settimeout(5.0)
            sock.connect((vsock_cid, vsock_port))
            sock.settimeout(None)
            return sock
        except OSError:
            try:
                sock.close()
            except OSError:
                pass
            raise
    raise OSError(f"no privileged AF_VSOCK source port available in {PRIV_PORT_START}..={PRIV_PORT_END}: {last_err}")


def _connect_upstream(vsock_cid: int, vsock_port: int) -> socket.socket:
    slirp_configured_port = _discover_slirp_proxy_port(0)
    if slirp_configured_port == 0 and os.path.exists("/dev/vsock") and hasattr(socket, "AF_VSOCK"):
        try:
            return _connect_privileged_vsock(vsock_cid, vsock_port)
        except OSError:
            pass
    slirp_host = os.environ.get("DICTATOR_LIBERATED_SLIRP_HOST", "10.0.2.2")
    slirp_port = slirp_configured_port if slirp_configured_port != 0 else vsock_port
    sock = socket.create_connection((slirp_host, slirp_port), timeout=10.0)
    try:
        token = _discover_slirp_proxy_token()
        if token is not None:
            sock.sendall(f"{SLIRP_AUTH_PREFIX}{token}\n".encode("ascii"))
        sock.settimeout(None)
        return sock
    except OSError:
        try:
            sock.close()
        except OSError:
            pass
        raise


def _relay_half(src: socket.socket, dst: socket.socket) -> None:
    try:
        while True:
            chunk = src.recv(65536)
            if not chunk:
                break
            dst.sendall(chunk)
    except OSError:
        pass
    finally:
        try:
            dst.shutdown(socket.SHUT_WR)
        except OSError:
            pass


def _handle_client(client: socket.socket, vsock_cid: int, vsock_port: int) -> None:
    upstream: socket.socket | None = None
    try:
        try:
            client.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        except OSError:
            pass
        upstream = _connect_upstream(vsock_cid, vsock_port)
        t_out = threading.Thread(target=_relay_half, args=(client, upstream), daemon=True)
        t_in = threading.Thread(target=_relay_half, args=(upstream, client), daemon=True)
        t_out.start()
        t_in.start()
        t_out.join()
        t_in.join()
    except OSError as exc:
        sys.stderr.write(f"host_proxy_vsock bridge error: {exc}\n")
        sys.stderr.flush()
    finally:
        for sock in (upstream, client):
            if sock is not None:
                try:
                    sock.close()
                except OSError:
                    pass


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Dictator privileged AF_VSOCK/SLIRP TCP bridge.")
    parser.add_argument(
        "--listen-host",
        default=os.environ.get("DICTATOR_LIBERATED_PROXY_LISTEN_HOST", "127.0.0.1"),
    )
    parser.add_argument(
        "--listen-port",
        type=int,
        default=int(os.environ.get("DICTATOR_LIBERATED_PROXY_LISTEN_PORT", "8080")),
    )
    parser.add_argument("--vsock-cid", type=int, default=2)
    parser.add_argument(
        "--vsock-port",
        type=int,
        default=int(os.environ.get("DICTATOR_LIBERATED_PROXY_VSOCK_PORT", "8080")),
    )
    args = parser.parse_args(argv)

    signal.signal(signal.SIGTERM, lambda _s, _f: os._exit(0))

    server = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    server.bind((args.listen_host, args.listen_port))
    server.listen(128)

    sem = threading.Semaphore(MAX_CLIENT_WORKERS)

    def _handle_with_sem(c: socket.socket) -> None:
        try:
            _handle_client(c, args.vsock_cid, args.vsock_port)
        finally:
            sem.release()

    try:
        while True:
            client, _ = server.accept()
            sem.acquire()
            try:
                threading.Thread(
                    target=_handle_with_sem,
                    args=(client,),
                    daemon=True,
                ).start()
            except Exception:
                sem.release()
                try:
                    client.close()
                except OSError:
                    pass
    finally:
        server.close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
