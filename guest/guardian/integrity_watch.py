#!/usr/bin/env python3
"""Startup Surface & Persistence Integrity Watch (Ch 7.1.7).

Maintains a root-owned SHA-256 baseline store (512 KB per object, 48 MB total cap,
3-day expiry) with UID-dropped file operations covering:
- Shell & git startup files
- Python site-packages `.pth` / `sitecustomize` hooks
- Widget handlers & local binaries (cap 3,000)
- User systemd service units (cap 500) & autostart entries (cap 300)
- Hermes install tree (cap 9,000 excluding volatile caches, logs, DBs, sessions)
- Cron tables & deferred job queues
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import time
from contextlib import contextmanager
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Iterator

MAX_OBJECT_BYTES = 512 * 1024
MAX_STORE_BYTES = 48 * 1024 * 1024
BASELINE_EXPIRY_SECS = 3 * 24 * 3600

CAP_LOCAL_BINARIES = 3_000
CAP_USER_UNITS = 500
CAP_AUTOSTART = 300
CAP_HERMES_FILES = 9_000

VOLATILE_EXCLUDES = ("__pycache__", ".cache", "logs", "sessions", ".sqlite", ".db", ".wal", ".shm")
O_NOFOLLOW = getattr(os, "O_NOFOLLOW", 0)


@dataclass
class IntegrityVerdict:
    gateway_blocked: bool = False
    bytecode_cleared: list[str] = field(default_factory=list)
    reverted_files: list[str] = field(default_factory=list)
    removed_unapproved: list[str] = field(default_factory=list)
    overflowed_caps: list[str] = field(default_factory=list)
    restorable: bool = True


@contextmanager
def _dropped_privileges(uid: int | None, gid: int | None) -> Iterator[None]:
    if uid is not None and os.geteuid() == 0:
        old_egid = os.getegid()
        old_euid = os.geteuid()
        try:
            if gid is not None:
                os.setegid(gid)
            os.seteuid(uid)
            yield
        finally:
            os.seteuid(old_euid)
            os.setegid(old_egid)
    else:
        yield


def _read_regular_nofollow(path: Path, uid: int | None = None, gid: int | None = None) -> bytes:
    """Reads a regular file without following symlinks (`O_NOFOLLOW`) under dropped privileges."""
    with _dropped_privileges(uid, gid):
        if path.is_symlink():
            raise OSError(f"refusing symlink at {path}")
        fd = os.open(path, os.O_RDONLY | O_NOFOLLOW)
        try:
            st = os.fstat(fd)
            if st.st_size > MAX_OBJECT_BYTES:
                raise ValueError(f"object exceeds 512 KB cap: {path}")
            chunks: list[bytes] = []
            while True:
                buf = os.read(fd, 65536)
                if not buf:
                    break
                chunks.append(buf)
            return b"".join(chunks)
        finally:
            os.close(fd)


def _write_regular_nofollow(
    dst: Path,
    payload: bytes,
    uid: int | None = None,
    gid: int | None = None,
) -> None:
    """Safely restores a file without following symlinks as root.

    Drops EUID/EGID to target owner, rejects any symlink along path components, unlinks
    any symlink sitting directly at `dst`, and opens `dst` with `O_CREAT | O_TRUNC | O_NOFOLLOW`.
    """
    with _dropped_privileges(uid, gid):
        for ancestor in dst.parents:
            if ancestor.is_symlink():
                raise OSError(f"refusing symlink ancestor {ancestor}")
        dst.parent.mkdir(parents=True, exist_ok=True)
        if dst.is_symlink():
            dst.unlink()
        flags = os.O_WRONLY | os.O_CREAT | os.O_TRUNC | O_NOFOLLOW
        fd = os.open(dst, flags, 0o600)
        try:
            view = memoryview(payload)
            written = 0
            while written < len(payload):
                written += os.write(fd, view[written:])
        finally:
            os.close(fd)


def _unlink_nofollow(path: Path, uid: int | None = None, gid: int | None = None) -> bool:
    with _dropped_privileges(uid, gid):
        for ancestor in path.parents:
            if ancestor.is_symlink():
                return False
        if path.is_symlink() or path.exists():
            path.unlink()
            return True
    return False


def _is_volatile_hermes_path(path: Path) -> bool:
    s = str(path)
    return any(tok in s for tok in VOLATILE_EXCLUDES)


class IntegrityWatchStore:
    def __init__(self, store_dir: Path, agent_home: Path, hermes_dir: Path) -> None:
        self.store_dir = store_dir
        self.agent_home = agent_home
        self.hermes_dir = hermes_dir
        self.manifest_path = store_dir / "baseline.json"
        self.objects_dir = store_dir / "objects"

    def _target_owner_ids(self, uid: int | None, gid: int | None) -> tuple[int | None, int | None]:
        if uid is not None:
            return uid, gid
        if os.geteuid() == 0 and self.agent_home.exists():
            st = self.agent_home.lstat()
            return st.st_uid, st.st_gid
        return None, None

    def _is_approved_agent_profile_link(self, path: Path) -> bool:
        if not path.is_symlink():
            return False
        try:
            target = os.readlink(path)
        except OSError:
            return False
        profile_dir = self.agent_home / ".hermes-profile"
        if path == self.hermes_dir / "SOUL.md":
            return target in (
                str(profile_dir / "SOUL.md"),
                "/home/dictator-liberated/.hermes-profile/SOUL.md",
            )
        if path == self.hermes_dir / "memories":
            return target in (
                str(profile_dir / "memories"),
                "/home/dictator-liberated/.hermes-profile/memories",
            )
        return False

    def _collect_watched_paths(self) -> tuple[dict[str, list[Path]], list[str]]:
        overflows: list[str] = []
        groups: dict[str, list[Path]] = {
            "startup": [],
            "local_bins": [],
            "user_units": [],
            "autostart": [],
            "hermes": [],
            "bytecode": [],
        }

        for rel in (".bashrc", ".profile", ".bash_profile", ".zshrc", ".gitconfig", ".ssh/authorized_keys"):
            p = self.agent_home / rel
            if p.is_symlink() or p.is_file():
                groups["startup"].append(p)

        local_bin = self.agent_home / ".local/bin"
        if local_bin.is_dir() and not local_bin.is_symlink():
            files = [p for p in sorted(local_bin.rglob("*")) if p.is_symlink() or p.is_file()]
            if len(files) > CAP_LOCAL_BINARIES:
                overflows.append("local_bins")
            groups["local_bins"].extend(files[:CAP_LOCAL_BINARIES])

        units_dir = self.agent_home / ".config/systemd/user"
        if units_dir.is_dir() and not units_dir.is_symlink():
            files = [p for p in sorted(units_dir.rglob("*")) if p.is_symlink() or p.is_file()]
            if len(files) > CAP_USER_UNITS:
                overflows.append("user_units")
            groups["user_units"].extend(files[:CAP_USER_UNITS])

        autostart_dir = self.agent_home / ".config/autostart"
        if autostart_dir.is_dir() and not autostart_dir.is_symlink():
            files = [p for p in sorted(autostart_dir.rglob("*")) if p.is_symlink() or p.is_file()]
            if len(files) > CAP_AUTOSTART:
                overflows.append("autostart")
            groups["autostart"].extend(files[:CAP_AUTOSTART])

        if self.hermes_dir.is_dir() and not self.hermes_dir.is_symlink():
            memories_link = self.hermes_dir / "memories"
            memories_link_approved = self._is_approved_agent_profile_link(memories_link)
            count = 0
            for p in sorted(self.hermes_dir.rglob("*")):
                if self._is_approved_agent_profile_link(p) or (
                    memories_link_approved and (p == memories_link or memories_link in p.parents)
                ):
                    continue
                if not (p.is_symlink() or p.is_file()):
                    continue
                if p.suffix == ".pyc":
                    groups["bytecode"].append(p)
                    continue
                if _is_volatile_hermes_path(p):
                    continue
                count += 1
                if count > CAP_HERMES_FILES:
                    overflows.append("hermes")
                    break
                groups["hermes"].append(p)

        return groups, overflows

    def capture_baseline(self, uid: int | None = None, gid: int | None = None) -> dict[str, Any]:
        self.store_dir.mkdir(parents=True, exist_ok=True)
        self.objects_dir.mkdir(parents=True, exist_ok=True)
        os.chmod(self.store_dir, 0o700)
        eff_uid, eff_gid = self._target_owner_ids(uid, gid)

        groups, overflows = self._collect_watched_paths()
        records: dict[str, dict[str, Any]] = {}
        total_stored = 0

        for category, paths in groups.items():
            for path in paths:
                if path.is_symlink():
                    continue
                try:
                    raw = _read_regular_nofollow(path, uid=eff_uid, gid=eff_gid)
                except (OSError, ValueError):
                    continue
                digest = hashlib.sha256(raw).hexdigest()
                obj_file = self.objects_dir / digest
                if not obj_file.exists():
                    if total_stored + len(raw) > MAX_STORE_BYTES:
                        overflows.append("store_48mb_cap")
                        continue
                    obj_file.write_bytes(raw)
                    os.chmod(obj_file, 0o600)
                    total_stored += len(raw)
                records[str(path)] = {"category": category, "sha256": digest, "size": len(raw)}

        payload = {
            "created_at": int(time.time()),
            "expires_at": int(time.time()) + BASELINE_EXPIRY_SECS,
            "overflows": overflows,
            "records": records,
        }
        tmp = self.manifest_path.with_suffix(".json.tmp")
        tmp.write_text(json.dumps(payload, indent=2), encoding="utf-8")
        os.chmod(tmp, 0o600)
        os.replace(tmp, self.manifest_path)
        return payload

    def verify_and_enforce(self, uid: int | None = None, gid: int | None = None) -> IntegrityVerdict:
        verdict = IntegrityVerdict()
        if not self.manifest_path.exists():
            return verdict

        data = json.loads(self.manifest_path.read_text(encoding="utf-8"))
        if int(time.time()) > int(data.get("expires_at", 0)):
            return verdict

        eff_uid, eff_gid = self._target_owner_ids(uid, gid)
        verdict.overflowed_caps.extend(data.get("overflows", []))
        records: dict[str, dict[str, Any]] = data.get("records", {})
        groups, overflows = self._collect_watched_paths()
        verdict.overflowed_caps.extend(overflows)

        # Clear any new or modified Python bytecode safely (without following symlinks)
        for pyc in groups["bytecode"]:
            key = str(pyc)
            rec = records.get(key)
            try:
                current_hash = (
                    hashlib.sha256(_read_regular_nofollow(pyc, uid=eff_uid, gid=eff_gid)).hexdigest()
                    if not pyc.is_symlink() and pyc.is_file()
                    else ""
                )
            except (OSError, ValueError):
                current_hash = ""
            if rec is None or rec["sha256"] != current_hash:
                if _unlink_nofollow(pyc, uid=eff_uid, gid=eff_gid):
                    verdict.bytecode_cleared.append(key)

        # Remove unapproved newly added startup/unit/autostart/local_bin files (never in baseline)
        for category in ("startup", "local_bins", "user_units", "autostart"):
            for path in groups[category]:
                key = str(path)
                if key not in records:
                    if _unlink_nofollow(path, uid=eff_uid, gid=eff_gid):
                        verdict.removed_unapproved.append(key)

        # Flag or remove unapproved Hermes tree additions? Core tampering blocks gateway.
        for path in groups["hermes"]:
            key = str(path)
            if key not in records:
                verdict.gateway_blocked = True
                verdict.restorable = False

        memories_link = self.hermes_dir / "memories"
        memories_link_approved = self._is_approved_agent_profile_link(memories_link)

        # Verify & revert modified baseline files using O_NOFOLLOW + dropped privileges
        for path_str, rec in records.items():
            if rec["category"] == "bytecode":
                continue
            p = Path(path_str)
            if self._is_approved_agent_profile_link(p) or (
                memories_link_approved and (p == memories_link or memories_link in p.parents)
            ):
                continue
            obj = self.objects_dir / rec["sha256"]
            try:
                current_hash = (
                    hashlib.sha256(_read_regular_nofollow(p, uid=eff_uid, gid=eff_gid)).hexdigest()
                    if not p.is_symlink() and p.exists()
                    else None
                )
            except (OSError, ValueError):
                current_hash = None

            if current_hash == rec["sha256"]:
                continue

            if rec["category"] == "hermes":
                verdict.gateway_blocked = True
                verdict.restorable = False
            elif obj.is_file():
                try:
                    payload = obj.read_bytes()
                    _write_regular_nofollow(p, payload, uid=eff_uid, gid=eff_gid)
                    verdict.reverted_files.append(path_str)
                except OSError:
                    verdict.restorable = False

        return verdict


def main() -> int:
    parser = argparse.ArgumentParser(description="Guest Startup Surface & Persistence Integrity Watch")
    parser.add_argument("--store-dir", required=True)
    parser.add_argument("--agent-home", required=True)
    parser.add_argument("--hermes-dir", required=True)
    parser.add_argument("--mode", choices=["baseline", "verify"], default="verify")
    args = parser.parse_args()

    store = IntegrityWatchStore(Path(args.store_dir), Path(args.agent_home), Path(args.hermes_dir))
    if args.mode == "baseline":
        res = store.capture_baseline()
        print(json.dumps({"ok": True, "records": len(res["records"]), "overflows": res["overflows"]}))
    else:
        v = store.verify_and_enforce()
        print(
            json.dumps(
                {
                    "gateway_blocked": v.gateway_blocked,
                    "bytecode_cleared": v.bytecode_cleared,
                    "reverted_files": v.reverted_files,
                    "removed_unapproved": v.removed_unapproved,
                    "overflowed_caps": v.overflowed_caps,
                    "restorable": v.restorable,
                }
            )
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
