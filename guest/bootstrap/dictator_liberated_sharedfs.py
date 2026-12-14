#!/usr/bin/env python3
"""Zero-dependency Linux /dev/fuse daemon for Dictator host shared folders.

Mounts a host-configured shared folder onto /home/dictator-liberated/shared/<name> inside
the guest VM by forwarding POSIX filesystem operations over Dictator's
authenticated host proxy (http://127.0.0.1:8080/harness/shared-fs -> virtio-vsock:8080).
Works on every Linux kernel with CONFIG_FUSE_FS (including Debian cloud kernels
where 9p/9pnet_virtio is omitted) and supports live hot-mounting without VM restart.
"""

import argparse
import base64
import ctypes
import errno
import http.client
import json
import os
import pwd
import signal
import stat
import struct
import sys
import time

# Linux FUSE opcodes (v7.8+)
FUSE_LOOKUP = 1
FUSE_FORGET = 2
FUSE_GETATTR = 3
FUSE_SETATTR = 4
FUSE_READLINK = 5
FUSE_MKDIR = 9
FUSE_UNLINK = 10
FUSE_RMDIR = 11
FUSE_RENAME = 12
FUSE_OPEN = 14
FUSE_READ = 15
FUSE_WRITE = 16
FUSE_STATFS = 17
FUSE_RELEASE = 18
FUSE_FSYNC = 20
FUSE_SETXATTR = 21
FUSE_GETXATTR = 22
FUSE_LISTXATTR = 23
FUSE_REMOVEXATTR = 24
FUSE_FLUSH = 25
FUSE_INIT = 26
FUSE_OPENDIR = 27
FUSE_READDIR = 28
FUSE_RELEASEDIR = 29
FUSE_FSYNCDIR = 30
FUSE_ACCESS = 34
FUSE_CREATE = 35
FUSE_DESTROY = 38
FUSE_BATCH_FORGET = 42
FUSE_RENAME2 = 45

FATTR_MODE = 1 << 0
FATTR_SIZE = 1 << 3
FATTR_ATIME = 1 << 4
FATTR_MTIME = 1 << 5
FATTR_ATIME_NOW = 1 << 7
FATTR_MTIME_NOW = 1 << 8

MS_RDONLY = 1
MS_NOSUID = 2
MS_NODEV = 4

# Verified against Linux x86_64 /usr/include/linux/fuse.h
IN_HDR_FMT = "<IIQQIIIHH"
IN_HDR_SIZE = struct.calcsize(IN_HDR_FMT)  # 40
OUT_HDR_FMT = "<IiQ"
OUT_HDR_SIZE = struct.calcsize(OUT_HDR_FMT)  # 16
INIT_IN_FMT = "<IIII"
INIT_OUT_FMT = "<IIIIHHIIHHIIH22s"
INIT_OUT_SIZE = struct.calcsize(INIT_OUT_FMT)  # 64
ATTR_FMT = "<QQQQQQIIIIIIIIII"
ATTR_SIZE = struct.calcsize(ATTR_FMT)  # 88
ENTRY_OUT_FMT = "<QQQQII"
ATTR_OUT_FMT = "<QII"
SETATTR_IN_FMT = "<IIQQQQQQIIIIIIII"
OPEN_IN_FMT = "<II"
OPEN_OUT_FMT = "<QIi"
CREATE_IN_FMT = "<IIII"
READ_IN_FMT = "<QQIIQII"
WRITE_IN_FMT = "<QQIIQII"
WRITE_OUT_FMT = "<II"
MKDIR_IN_FMT = "<II"
RENAME_IN_FMT = "<Q"
RENAME2_IN_FMT = "<QII"
FORGET_IN_FMT = "<Q"
BATCH_FORGET_IN_FMT = "<II"
FORGET_ONE_FMT = "<QQ"
STATFS_OUT_FMT = "<QQQQQIIII24s"
DIRENT_FMT = "<QQII"
DIRENT_SIZE = struct.calcsize(DIRENT_FMT)  # 24

assert IN_HDR_SIZE == 40
assert OUT_HDR_SIZE == 16
assert INIT_OUT_SIZE == 64
assert ATTR_SIZE == 88
assert DIRENT_SIZE == 24


class HostSharedFsClient:
    def __init__(self, host: str, port: int, share: str) -> None:
        self.host = host
        self.port = port
        self.share = share

    def call(self, op: str, **kwargs) -> dict:
        payload = {"share": self.share, "op": op}
        payload.update(kwargs)
        body = json.dumps(payload, separators=(",", ":")).encode("utf-8")
        conn = http.client.HTTPConnection(self.host, self.port, timeout=15)
        try:
            conn.request(
                "POST",
                "/harness/shared-fs",
                body=body,
                headers={"Content-Type": "application/json", "Connection": "close"},
            )
            resp = conn.getresponse()
            raw = resp.read()
            if resp.status != 200:
                return {"errno": errno.EIO}
            return json.loads(raw.decode("utf-8"))
        except Exception:
            return {"errno": errno.EIO}
        finally:
            try:
                conn.close()
            except Exception:
                pass


class DictatorLiberatedSharedFsDaemon:
    def __init__(
        self,
        client: HostSharedFsClient,
        uid: int,
        gid: int,
        read_only: bool,
    ) -> None:
        self.client = client
        self.uid = uid
        self.gid = gid
        self.read_only = read_only
        self.next_nodeid = 2
        self.id_to_path: dict[int, str] = {1: ""}
        self.path_to_id: dict[str, int] = {"": 1}
        self.nlookup: dict[int, int] = {1: 1}
        self.next_fh = 1
        self.dir_cache: dict[int, list[dict]] = {}
        self.running = True

    def _inc_lookup(self, nodeid: int, count: int = 1) -> None:
        if nodeid != 1:
            self.nlookup[nodeid] = self.nlookup.get(nodeid, 0) + count

    def _evict_node(self, nodeid: int) -> None:
        if nodeid == 1:
            return
        path = self.id_to_path.pop(nodeid, None)
        if path is not None and self.path_to_id.get(path) == nodeid:
            self.path_to_id.pop(path, None)
        self.nlookup.pop(nodeid, None)

    def _forget(self, nodeid: int, nlookup: int) -> None:
        if nodeid == 1:
            return
        remaining = self.nlookup.get(nodeid, 0) - nlookup
        if remaining <= 0:
            self._evict_node(nodeid)
        else:
            self.nlookup[nodeid] = remaining

    def _node_for_path(self, rel_path: str) -> int:
        clean = rel_path.strip("/")
        existing = self.path_to_id.get(clean)
        if existing is not None:
            return existing
        nid = self.next_nodeid
        self.next_nodeid += 1
        self.id_to_path[nid] = clean
        self.path_to_id[clean] = nid
        return nid

    def _child_path(self, parent_id: int, name: str) -> str | None:
        parent = self.id_to_path.get(parent_id)
        if parent is None:
            return None
        if not name or "/" in name or name in (".", ".."):
            return None
        return f"{parent}/{name}" if parent else name

    def _pack_attr(self, nodeid: int, attr: dict) -> bytes:
        mode = int(attr.get("mode", stat.S_IFREG | 0o644))
        if self.read_only:
            mode &= ~0o222
        size = int(attr.get("size", 0))
        blocks = int(attr.get("blocks", (size + 511) // 512))
        atime = int(attr.get("atime", 0))
        mtime = int(attr.get("mtime", 0))
        ctime = int(attr.get("ctime", mtime))
        nlink = max(1, int(attr.get("nlink", 1)))
        return struct.pack(
            ATTR_FMT,
            nodeid,
            size,
            blocks,
            atime,
            mtime,
            ctime,
            0,
            0,
            0,
            mode,
            nlink,
            self.uid,
            self.gid,
            0,
            4096,
            0,
        )

    def _pack_entry(self, nodeid: int, attr: dict) -> bytes:
        return struct.pack(ENTRY_OUT_FMT, nodeid, 1, 1, 1, 0, 0) + self._pack_attr(nodeid, attr)

    def _pack_attr_out(self, nodeid: int, attr: dict) -> bytes:
        return struct.pack(ATTR_OUT_FMT, 1, 0, 0) + self._pack_attr(nodeid, attr)

    def _reply(self, fd: int, unique: int, err: int, payload: bytes = b"") -> None:
        hdr = struct.pack(OUT_HDR_FMT, OUT_HDR_SIZE + len(payload), -abs(err) if err else 0, unique)
        try:
            os.write(fd, hdr + payload)
        except OSError:
            pass

    def handle_packet(self, fd: int, data: bytes) -> None:
        if len(data) < IN_HDR_SIZE:
            return
        _len, opcode, unique, nodeid, _uid, _gid, _pid, _ext, _pad = struct.unpack_from(
            IN_HDR_FMT, data, 0
        )
        body = data[IN_HDR_SIZE:]

        if opcode == FUSE_FORGET:
            if len(body) >= 8:
                (nlookup,) = struct.unpack_from(FORGET_IN_FMT, body, 0)
                self._forget(nodeid, nlookup)
            return
        if opcode == FUSE_BATCH_FORGET:
            if len(body) >= 8:
                count, _dummy = struct.unpack_from(BATCH_FORGET_IN_FMT, body, 0)
                offset = 8
                for _ in range(count):
                    if offset + 16 > len(body):
                        break
                    fnid, nlookup = struct.unpack_from(FORGET_ONE_FMT, body, offset)
                    offset += 16
                    self._forget(fnid, nlookup)
            return
        if opcode == FUSE_DESTROY:
            self.running = False
            self._reply(fd, unique, 0)
            return

        if opcode == FUSE_INIT:
            if len(body) >= 16:
                _maj, in_min, max_ra, _flags = struct.unpack_from(INIT_IN_FMT, body, 0)
            else:
                in_min, max_ra = 31, 131072
            out_min = min(in_min, 31)
            payload = struct.pack(
                INIT_OUT_FMT,
                7,
                out_min,
                min(max_ra, 131072),
                0,
                16,
                12,
                131072,
                1,
                32,
                0,
                0,
                0,
                0,
                b"\x00" * 22,
            )
            self._reply(fd, unique, 0, payload)
            return

        if opcode == FUSE_LOOKUP:
            name = body.split(b"\x00", 1)[0].decode("utf-8", errors="surrogateescape")
            child = self._child_path(nodeid, name)
            if child is None:
                self._reply(fd, unique, errno.ENOENT)
                return
            res = self.client.call("getattr", path=child)
            err = int(res.get("errno", errno.EIO))
            if err != 0:
                self._reply(fd, unique, err)
                return
            cid = self._node_for_path(child)
            self._inc_lookup(cid)
            self._reply(fd, unique, 0, self._pack_entry(cid, res.get("attr") or {}))
            return

        if opcode == FUSE_GETATTR:
            rel = self.id_to_path.get(nodeid)
            if rel is None:
                self._reply(fd, unique, errno.ENOENT)
                return
            res = self.client.call("getattr", path=rel)
            err = int(res.get("errno", errno.EIO))
            if err != 0:
                self._reply(fd, unique, err)
                return
            self._reply(fd, unique, 0, self._pack_attr_out(nodeid, res.get("attr") or {}))
            return

        if opcode == FUSE_SETATTR:
            if self.read_only:
                self._reply(fd, unique, errno.EROFS)
                return
            rel = self.id_to_path.get(nodeid)
            if rel is None:
                self._reply(fd, unique, errno.ENOENT)
                return
            vals = struct.unpack_from(SETATTR_IN_FMT, body, 0)
            valid = vals[0]
            size_val = vals[3]
            atime_val = vals[5]
            mtime_val = vals[6]
            mode_val = vals[11]
            req: dict = {"path": rel}
            if valid & FATTR_SIZE:
                req["size"] = size_val
            if valid & FATTR_MODE:
                req["mode"] = mode_val & 0o7777
            now_s = int(time.time())
            if valid & FATTR_ATIME_NOW:
                req["atime"] = now_s
            elif valid & FATTR_ATIME:
                req["atime"] = atime_val
            if valid & FATTR_MTIME_NOW:
                req["mtime"] = now_s
            elif valid & FATTR_MTIME:
                req["mtime"] = mtime_val
            res = self.client.call("setattr", **req)
            err = int(res.get("errno", errno.EIO))
            if err != 0:
                self._reply(fd, unique, err)
                return
            self._reply(fd, unique, 0, self._pack_attr_out(nodeid, res.get("attr") or {}))
            return

        if opcode == FUSE_READLINK:
            rel = self.id_to_path.get(nodeid)
            if rel is None:
                self._reply(fd, unique, errno.ENOENT)
                return
            res = self.client.call("readlink", path=rel)
            err = int(res.get("errno", errno.EIO))
            if err != 0:
                self._reply(fd, unique, err)
                return
            target = str(res.get("target") or "").encode("utf-8")
            self._reply(fd, unique, 0, target)
            return

        if opcode == FUSE_OPEN:
            flags = struct.unpack_from(OPEN_IN_FMT, body, 0)[0] if len(body) >= 8 else 0
            if self.read_only and (flags & (os.O_WRONLY | os.O_RDWR | os.O_CREAT | os.O_TRUNC)):
                self._reply(fd, unique, errno.EROFS)
                return
            fh = self.next_fh
            self.next_fh += 1
            self._reply(fd, unique, 0, struct.pack(OPEN_OUT_FMT, fh, 0, 0))
            return

        if opcode == FUSE_CREATE:
            if self.read_only:
                self._reply(fd, unique, errno.EROFS)
                return
            _flags, mode, _umask, _oflags = struct.unpack_from(CREATE_IN_FMT, body, 0)
            name = body[16:].split(b"\x00", 1)[0].decode("utf-8", errors="surrogateescape")
            child = self._child_path(nodeid, name)
            if child is None:
                self._reply(fd, unique, errno.EINVAL)
                return
            res = self.client.call("create", path=child, mode=mode & 0o777)
            err = int(res.get("errno", errno.EIO))
            if err != 0:
                self._reply(fd, unique, err)
                return
            cid = self._node_for_path(child)
            self._inc_lookup(cid)
            fh = self.next_fh
            self.next_fh += 1
            payload = self._pack_entry(cid, res.get("attr") or {}) + struct.pack(
                OPEN_OUT_FMT, fh, 0, 0
            )
            self._reply(fd, unique, 0, payload)
            return

        if opcode == FUSE_READ:
            rel = self.id_to_path.get(nodeid)
            if rel is None:
                self._reply(fd, unique, errno.ENOENT)
                return
            _fh, offset, size, _rf, _lo, _fl, _p = struct.unpack_from(READ_IN_FMT, body, 0)
            res = self.client.call("read", path=rel, offset=offset, size=min(size, 131072))
            err = int(res.get("errno", errno.EIO))
            if err != 0:
                self._reply(fd, unique, err)
                return
            raw = base64.b64decode(res.get("data_b64") or "")
            self._reply(fd, unique, 0, raw)
            return

        if opcode == FUSE_WRITE:
            if self.read_only:
                self._reply(fd, unique, errno.EROFS)
                return
            rel = self.id_to_path.get(nodeid)
            if rel is None:
                self._reply(fd, unique, errno.ENOENT)
                return
            _fh, offset, size, _wf, _lo, _fl, _p = struct.unpack_from(WRITE_IN_FMT, body, 0)
            chunk = body[40 : 40 + size]
            res = self.client.call(
                "write",
                path=rel,
                offset=offset,
                data_b64=base64.b64encode(chunk).decode("ascii"),
            )
            err = int(res.get("errno", errno.EIO))
            if err != 0:
                self._reply(fd, unique, err)
                return
            written = int(res.get("written", len(chunk)))
            self._reply(fd, unique, 0, struct.pack(WRITE_OUT_FMT, written, 0))
            return

        if opcode == FUSE_MKDIR:
            if self.read_only:
                self._reply(fd, unique, errno.EROFS)
                return
            mode, _umask = struct.unpack_from(MKDIR_IN_FMT, body, 0)
            name = body[8:].split(b"\x00", 1)[0].decode("utf-8", errors="surrogateescape")
            child = self._child_path(nodeid, name)
            if child is None:
                self._reply(fd, unique, errno.EINVAL)
                return
            res = self.client.call("mkdir", path=child, mode=mode & 0o777)
            err = int(res.get("errno", errno.EIO))
            if err != 0:
                self._reply(fd, unique, err)
                return
            cid = self._node_for_path(child)
            self._inc_lookup(cid)
            self._reply(fd, unique, 0, self._pack_entry(cid, res.get("attr") or {}))
            return

        if opcode == FUSE_UNLINK:
            if self.read_only:
                self._reply(fd, unique, errno.EROFS)
                return
            name = body.split(b"\x00", 1)[0].decode("utf-8", errors="surrogateescape")
            child = self._child_path(nodeid, name)
            if child is None:
                self._reply(fd, unique, errno.EINVAL)
                return
            res = self.client.call("unlink", path=child)
            err = int(res.get("errno", errno.EIO))
            if err == 0:
                evicted_nid = self.path_to_id.pop(child, None)
                if evicted_nid is not None and evicted_nid != 1 and self.nlookup.get(evicted_nid, 0) <= 0:
                    self.id_to_path.pop(evicted_nid, None)
                    self.nlookup.pop(evicted_nid, None)
            self._reply(fd, unique, err)
            return

        if opcode == FUSE_RMDIR:
            if self.read_only:
                self._reply(fd, unique, errno.EROFS)
                return
            name = body.split(b"\x00", 1)[0].decode("utf-8", errors="surrogateescape")
            child = self._child_path(nodeid, name)
            if child is None:
                self._reply(fd, unique, errno.EINVAL)
                return
            res = self.client.call("rmdir", path=child)
            err = int(res.get("errno", errno.EIO))
            if err == 0:
                evicted_nid = self.path_to_id.pop(child, None)
                if evicted_nid is not None and evicted_nid != 1 and self.nlookup.get(evicted_nid, 0) <= 0:
                    self.id_to_path.pop(evicted_nid, None)
                    self.nlookup.pop(evicted_nid, None)
            self._reply(fd, unique, err)
            return

        if opcode in (FUSE_RENAME, FUSE_RENAME2):
            if self.read_only:
                self._reply(fd, unique, errno.EROFS)
                return
            if opcode == FUSE_RENAME2:
                newdir, _flags, _pad = struct.unpack_from(RENAME2_IN_FMT, body, 0)
                rest = body[16:]
            else:
                (newdir,) = struct.unpack_from(RENAME_IN_FMT, body, 0)
                rest = body[8:]
            parts = rest.split(b"\x00", 2)
            if len(parts) < 2:
                self._reply(fd, unique, errno.EINVAL)
                return
            old_name = parts[0].decode("utf-8", errors="surrogateescape")
            new_name = parts[1].decode("utf-8", errors="surrogateescape")
            old_path = self._child_path(nodeid, old_name)
            new_path = self._child_path(newdir, new_name)
            if old_path is None or new_path is None:
                self._reply(fd, unique, errno.EINVAL)
                return
            res = self.client.call("rename", path=old_path, new_path=new_path)
            err = int(res.get("errno", errno.EIO))
            if err == 0 and old_path != new_path:
                overwritten_nid = self.path_to_id.pop(new_path, None)
                if overwritten_nid is not None and overwritten_nid != 1:
                    self.id_to_path.pop(overwritten_nid, None)
                    self.nlookup.pop(overwritten_nid, None)
                old_nid = self.path_to_id.pop(old_path, None)
                if old_nid is not None:
                    self.id_to_path[old_nid] = new_path
                    self.path_to_id[new_path] = old_nid
                old_prefix = old_path + "/"
                new_prefix = new_path + "/"
                for nid, cached_path in list(self.id_to_path.items()):
                    if nid == 1 or not cached_path.startswith(old_prefix):
                        continue
                    updated_path = new_prefix + cached_path[len(old_prefix) :]
                    if self.path_to_id.get(cached_path) == nid:
                        self.path_to_id.pop(cached_path, None)
                    dst_overwritten = self.path_to_id.pop(updated_path, None)
                    if dst_overwritten is not None and dst_overwritten not in (1, nid):
                        self.id_to_path.pop(dst_overwritten, None)
                        self.nlookup.pop(dst_overwritten, None)
                    self.id_to_path[nid] = updated_path
                    self.path_to_id[updated_path] = nid
            self._reply(fd, unique, err)
            return

        if opcode == FUSE_OPENDIR:
            rel = self.id_to_path.get(nodeid)
            if rel is None:
                self._reply(fd, unique, errno.ENOENT)
                return
            res = self.client.call("readdir", path=rel)
            err = int(res.get("errno", errno.EIO))
            if err != 0:
                self._reply(fd, unique, err)
                return
            fh = self.next_fh
            self.next_fh += 1
            entries = [{"name": ".", "ino": nodeid, "dtype": 4}, {"name": "..", "ino": 1, "dtype": 4}]
            for item in res.get("entries") or []:
                name = str(item.get("name") or "")
                if not name or "/" in name:
                    continue
                cpath = f"{rel}/{name}" if rel else name
                cid = self._node_for_path(cpath)
                entries.append({"name": name, "ino": cid, "dtype": int(item.get("dtype", 0))})
            self.dir_cache[fh] = entries
            self._reply(fd, unique, 0, struct.pack(OPEN_OUT_FMT, fh, 0, 0))
            return

        if opcode == FUSE_READDIR:
            fh, offset, size, _rf, _lo, _fl, _p = struct.unpack_from(READ_IN_FMT, body, 0)
            entries = self.dir_cache.get(fh)
            if entries is None:
                rel = self.id_to_path.get(nodeid)
                if rel is None:
                    self._reply(fd, unique, errno.ENOENT)
                    return
                res = self.client.call("readdir", path=rel)
                if int(res.get("errno", errno.EIO)) != 0:
                    self._reply(fd, unique, int(res.get("errno", errno.EIO)))
                    return
                entries = [{"name": ".", "ino": nodeid, "dtype": 4}, {"name": "..", "ino": 1, "dtype": 4}]
                for item in res.get("entries") or []:
                    name = str(item.get("name") or "")
                    if not name or "/" in name:
                        continue
                    cpath = f"{rel}/{name}" if rel else name
                    cid = self._node_for_path(cpath)
                    entries.append({"name": name, "ino": cid, "dtype": int(item.get("dtype", 0))})
            out = bytearray()
            idx = int(offset)
            while idx < len(entries):
                ent = entries[idx]
                name_b = ent["name"].encode("utf-8", errors="surrogateescape")
                rec_len = (DIRENT_SIZE + len(name_b) + 7) & ~7
                if len(out) + rec_len > size:
                    break
                pad_len = rec_len - DIRENT_SIZE - len(name_b)
                out.extend(
                    struct.pack(DIRENT_FMT, ent["ino"], idx + 1, len(name_b), ent["dtype"])
                )
                out.extend(name_b)
                if pad_len:
                    out.extend(b"\x00" * pad_len)
                idx += 1
            self._reply(fd, unique, 0, bytes(out))
            return

        if opcode == FUSE_RELEASEDIR:
            if len(body) >= 8:
                (fh,) = struct.unpack_from("<Q", body, 0)
                self.dir_cache.pop(fh, None)
            self._reply(fd, unique, 0)
            return

        if opcode in (FUSE_RELEASE, FUSE_FLUSH, FUSE_FSYNC, FUSE_FSYNCDIR, FUSE_ACCESS):
            self._reply(fd, unique, 0)
            return

        if opcode == FUSE_STATFS:
            res = self.client.call("statfs", path="")
            st = res.get("statfs") or {}
            payload = struct.pack(
                STATFS_OUT_FMT,
                int(st.get("blocks", 10485760)),
                int(st.get("bfree", 5242880)),
                int(st.get("bavail", 5242880)),
                int(st.get("files", 1048576)),
                int(st.get("ffree", 524288)),
                int(st.get("bsize", 4096)),
                int(st.get("namelen", 255)),
                int(st.get("frsize", 4096)),
                0,
                b"\x00" * 24,
            )
            self._reply(fd, unique, 0, payload)
            return

        if opcode in (FUSE_GETXATTR, FUSE_LISTXATTR, FUSE_SETXATTR, FUSE_REMOVEXATTR):
            self._reply(fd, unique, errno.ENOSYS)
            return

        self._reply(fd, unique, errno.ENOSYS)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--share", required=True)
    parser.add_argument("--mountpoint", required=True)
    parser.add_argument("--read-only", action="store_true")
    parser.add_argument("--proxy-host", default="127.0.0.1")
    parser.add_argument("--proxy-port", type=int, default=8080)
    parser.add_argument("--uid", type=int, default=-1)
    parser.add_argument("--gid", type=int, default=-1)
    parser.add_argument("--pidfile", default="")
    args = parser.parse_args()

    uid, gid = args.uid, args.gid
    if uid < 0 or gid < 0:
        try:
            pw = pwd.getpwnam("dictator-liberated")
            uid = pw.pw_uid if uid < 0 else uid
            gid = pw.pw_gid if gid < 0 else gid
        except KeyError:
            uid = 1000 if uid < 0 else uid
            gid = 1000 if gid < 0 else gid

    os.makedirs(args.mountpoint, exist_ok=True)
    fd = os.open("/dev/fuse", os.O_RDWR)

    libc = ctypes.CDLL("libc.so.6", use_errno=True)
    libc.mount.argtypes = [
        ctypes.c_char_p,
        ctypes.c_char_p,
        ctypes.c_char_p,
        ctypes.c_ulong,
        ctypes.c_char_p,
    ]
    libc.mount.restype = ctypes.c_int

    flags = MS_NOSUID | MS_NODEV | (MS_RDONLY if args.read_only else 0)
    opts = (
        f"fd={fd},rootmode=40000,user_id={uid},group_id={gid},allow_other,default_permissions"
    ).encode("utf-8")
    source = f"dictator-liberated:{args.share}".encode("utf-8")
    target = args.mountpoint.encode("utf-8")

    rc = libc.mount(source, target, b"fuse.dictator-liberated", flags, opts)
    if rc != 0:
        err = ctypes.get_errno()
        os.close(fd)
        sys.stderr.write(f"dictator-liberated-sharedfs mount failed for {args.mountpoint}: errno={err}\n")
        return 1

    if args.pidfile:
        try:
            with open(args.pidfile, "w", encoding="utf-8") as pf:
                pf.write(f"{os.getpid()}\n")
        except OSError:
            pass

    client = HostSharedFsClient(args.proxy_host, args.proxy_port, args.share)
    daemon = DictatorLiberatedSharedFsDaemon(client, uid=uid, gid=gid, read_only=args.read_only)

    def _stop(_signum, _frame):
        daemon.running = False

    signal.signal(signal.SIGTERM, _stop)
    signal.signal(signal.SIGINT, _stop)

    try:
        while daemon.running:
            try:
                req = os.read(fd, 135168)
            except InterruptedError:
                continue
            except OSError as exc:
                if exc.errno in (errno.ENODEV, errno.EBADF):
                    break
                continue
            if not req:
                break
            daemon.handle_packet(fd, req)
    finally:
        try:
            os.close(fd)
        except OSError:
            pass
        if args.pidfile:
            try:
                os.unlink(args.pidfile)
            except OSError:
                pass
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
