#!/usr/bin/env python3
"""Root Guest Guardian Daemon (Ch 7.1.6).

- Communicates with host proxy over reserved vsock ports (512..=1023).
- Tracks child processes via kernel netlink proc connector with 1s `/proc` polling fallback.
- Isolates processes into per-window cgroups v2 (or ambiguous cgroup on overlapping clean turns).
- Delays sweeping by 15 minutes when task delegation is active; terminates persistent code-kernel
  runners at turn end; separates benign helpers into a helpers sub-group.
- Freezes unknown background processes (`cgroup.freeze = 1`) and prompts host/owner, auto-killing
  after 30 minutes (`1,800s`) if unanswered.
- Restricts process tracing via `kernel.yama.ptrace_scope` and configures NAT DNS resolver.
"""

from __future__ import annotations

import json
import os
import pwd
import signal
import socket
import struct
import time
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

AF_NETLINK = 16
NETLINK_CONNECTOR = 11
CN_IDX_PROC = 1
CN_VAL_PROC = 1
PROC_CN_MCAST_LISTEN = 1

AF_VSOCK = 40
VMADDR_CID_HOST = 2
HOST_PROXY_PORT = 8080
RESERVED_PORT_MIN = 512
RESERVED_PORT_MAX = 1023

CGROUP_ROOT = Path("/sys/fs/cgroup/dictator-liberated.slice")
DELEGATION_SWEEP_DELAY_SECS = 15 * 60
FROZEN_AUTOKILL_SECS = 30 * 60
POLL_INTERVAL_SECS = 1.0
BENIGN_HELPER_NAMES = frozenset({"socat", "dbus-daemon", "pipewire", "wireplumber", "xdg-desktop-portal"})


@dataclass
class TrackedProcess:
    pid: int
    ppid: int
    comm: str
    window_id: str
    first_seen: float = field(default_factory=time.monotonic)
    frozen_at: float | None = None
    is_helper: bool = False


class GuardianDaemon:
    def __init__(self, agent_uid: int = 1000) -> None:
        self.agent_uid = agent_uid
        self.active_windows: set[str] = set()
        self.delegation_until: float = 0.0
        self.tracked: dict[int, TrackedProcess] = {}
        self.code_kernel_pids: set[int] = set()

    def apply_kernel_hardening(self) -> None:
        ptrace_path = Path("/proc/sys/kernel/yama/ptrace_scope")
        if ptrace_path.exists():
            try:
                ptrace_path.write_text("2\n", encoding="utf-8")
            except OSError:
                pass

    def configure_nat_dns(self, nameserver: str = "127.0.0.1") -> None:
        # Leave /etc/resolv.conf untouched; egress_firewall.sh redirects outbound
        # DNS to the local proxy (:5353), whereas overwriting /etc/resolv.conf
        # with 127.0.0.1 breaks guest DNS resolution.
        return

    def open_netlink_proc_socket(self) -> socket.socket | None:
        try:
            sock = socket.socket(AF_NETLINK, socket.SOCK_DGRAM, NETLINK_CONNECTOR)
            sock.bind((os.getpid(), CN_IDX_PROC))
            # nlmsghdr(16) + cn_msg(20) + op(4)
            cn_data = struct.pack("=IIHHII", CN_IDX_PROC, CN_VAL_PROC, 0, 0, 4, 0)
            op = struct.pack("=I", PROC_CN_MCAST_LISTEN)
            total_len = 16 + len(cn_data) + len(op)
            nlhdr = struct.pack("=IHHII", total_len, 3, 0, 1, os.getpid())
            sock.send(nlhdr + cn_data + op)
            sock.settimeout(POLL_INTERVAL_SECS)
            return sock
        except OSError:
            return None

    def ensure_cgroup(self, sub_name: str) -> Path:
        cg = CGROUP_ROOT / sub_name
        try:
            cg.mkdir(parents=True, exist_ok=True)
        except OSError:
            pass
        return cg

    def assign_to_cgroup(self, pid: int, sub_name: str) -> None:
        cg = self.ensure_cgroup(sub_name)
        procs_file = cg / "cgroup.procs"
        try:
            procs_file.write_text(f"{pid}\n", encoding="utf-8")
        except OSError:
            pass

    def freeze_cgroup(self, sub_name: str, freeze: bool) -> None:
        freeze_file = self.ensure_cgroup(sub_name) / "cgroup.freeze"
        try:
            freeze_file.write_text("1\n" if freeze else "0\n", encoding="utf-8")
        except OSError:
            pass

    def scan_agent_processes(self) -> dict[int, tuple[int, str]]:
        found: dict[int, tuple[int, str]] = {}
        proc = Path("/proc")
        for entry in proc.iterdir():
            if not entry.name.isdigit():
                continue
            pid = int(entry.name)
            try:
                status = (entry / "status").read_text(encoding="utf-8", errors="ignore")
            except OSError:
                continue
            uid_line = next((l for l in status.splitlines() if l.startswith("Uid:")), "")
            ppid_line = next((l for l in status.splitlines() if l.startswith("PPid:")), "")
            name_line = next((l for l in status.splitlines() if l.startswith("Name:")), "")
            try:
                real_uid = int(uid_line.split()[1])
                ppid = int(ppid_line.split()[1])
            except (IndexError, ValueError):
                continue
            if real_uid != self.agent_uid:
                continue
            comm = name_line.split(":", 1)[1].strip() if ":" in name_line else ""
            found[pid] = (ppid, comm)
        return found

    def notify_host_guardian(self, route: str, payload: dict[str, Any]) -> dict[str, Any]:
        body = json.dumps(payload).encode("utf-8")
        req = (
            f"POST {route} HTTP/1.1\r\n"
            f"Host: 127.0.0.1:{HOST_PROXY_PORT}\r\n"
            f"Content-Type: application/json\r\n"
            f"Content-Length: {len(body)}\r\n"
            f"Connection: close\r\n\r\n"
        ).encode("ascii") + body
        sock: socket.socket | None = None
        try:
            sock = socket.socket(AF_VSOCK, socket.SOCK_STREAM)
            sock.settimeout(3.0)
            bound = False
            for p in range(RESERVED_PORT_MIN, RESERVED_PORT_MAX + 1):
                try:
                    sock.bind((0xFFFFFFFF, p))
                    bound = True
                    break
                except OSError:
                    continue
            if not bound:
                return {}
            sock.connect((VMADDR_CID_HOST, HOST_PROXY_PORT))
            sock.sendall(req)
            raw = sock.recv(65536)
            _, _, resp_body = raw.partition(b"\r\n\r\n")
            return json.loads(resp_body.decode("utf-8")) if resp_body else {}
        except Exception:
            return {}
        finally:
            if sock is not None:
                try:
                    sock.close()
                except OSError:
                    pass

    def on_turn_end(self, window_id: str, delegation_used: bool) -> None:
        self.active_windows.discard(window_id)
        if delegation_used:
            self.delegation_until = max(self.delegation_until, time.monotonic() + DELEGATION_SWEEP_DELAY_SECS)

        for pid in list(self.code_kernel_pids):
            try:
                os.kill(pid, signal.SIGTERM)
            except OSError:
                pass
            self.code_kernel_pids.discard(pid)

        if time.monotonic() < self.delegation_until:
            return

        now = time.monotonic()
        for pid, proc in list(self.tracked.items()):
            if proc.window_id != window_id or proc.is_helper:
                continue
            if proc.frozen_at is None:
                cg_name = f"frozen-{pid}"
                self.assign_to_cgroup(pid, cg_name)
                self.freeze_cgroup(cg_name, True)
                proc.frozen_at = now
                self.notify_host_guardian(
                    "/harness/guardian/result",
                    {
                        "job_id": f"freeze-{pid}",
                        "ok": True,
                        "event": "process_frozen",
                        "pid": pid,
                        "comm": proc.comm,
                        "window_id": window_id,
                    },
                )

    def sweep_frozen_timeouts(self) -> None:
        now = time.monotonic()
        for pid, proc in list(self.tracked.items()):
            if proc.frozen_at is not None and (now - proc.frozen_at) >= FROZEN_AUTOKILL_SECS:
                try:
                    os.kill(pid, signal.SIGKILL)
                except OSError:
                    pass
                self.tracked.pop(pid, None)

    def run_once(self, netlink_sock: socket.socket | None) -> None:
        if netlink_sock is not None:
            try:
                netlink_sock.recv(4096)
            except OSError:
                pass

        current = self.scan_agent_processes()
        for pid in list(self.tracked.keys()):
            if pid not in current:
                self.tracked.pop(pid, None)

        window = (
            next(iter(self.active_windows))
            if len(self.active_windows) == 1
            else ("ambiguous" if len(self.active_windows) > 1 else "idle")
        )

        for pid, (ppid, comm) in current.items():
            if pid not in self.tracked:
                is_helper = comm in BENIGN_HELPER_NAMES
                cg = "helpers" if is_helper else f"window-{window}"
                self.assign_to_cgroup(pid, cg)
                self.tracked[pid] = TrackedProcess(
                    pid=pid, ppid=ppid, comm=comm, window_id=window, is_helper=is_helper
                )

        self.sweep_frozen_timeouts()

    def run_forever(self) -> None:
        self.apply_kernel_hardening()
        self.configure_nat_dns()
        nl = self.open_netlink_proc_socket()
        while True:
            self.run_once(nl)
            if nl is None:
                time.sleep(POLL_INTERVAL_SECS)


def _resolve_agent_uid() -> int:
    env_uid = os.environ.get("DICTATOR_LIBERATED_AGENT_UID", "").strip()
    if env_uid:
        return int(env_uid)
    try:
        return pwd.getpwnam("dictator-liberated").pw_uid
    except KeyError:
        return 1000


def main() -> int:
    uid = _resolve_agent_uid()
    daemon = GuardianDaemon(agent_uid=uid)
    daemon.run_forever()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
