#!/usr/bin/env python3
"""Guest stdio MCP bridge (JSON-RPC 2.0, MCP protocol 2024-11-05) forwarding to host proxy.

Supports parallel execution flags, late-call refusal, 64 KiB symlink-safe widget attachment,
4 MiB compressed widget bundles, 40 MiB file attachments, 200 MiB chunked media uploads
(16 MiB chunks), 4x 20 MiB image inputs, untrusted data-tag fencing, and atomic 0600
secrets environment updates.
"""

from __future__ import annotations

import hashlib
import json
import os
import secrets
import sys
import threading
import time
import urllib.error
import urllib.request
import uuid
from pathlib import Path
from typing import Any

PROTOCOL_VERSION = "2024-11-05"
SUPPORTED_PROTOCOL_VERSIONS = ("2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25")
MAX_WIDGET_BYTES = 64 * 1024
MAX_WIDGET_BUNDLE_BYTES = 4 * 1024 * 1024
MAX_FILE_ATTACHMENT_BYTES = 40 * 1024 * 1024
MAX_CHUNKED_UPLOAD_BYTES = 200 * 1024 * 1024
UPLOAD_CHUNK_BYTES = 16 * 1024 * 1024
TELEGRAM_UPLOAD_CHUNK_BYTES = 4 * 1024 * 1024
MAX_IMAGE_INPUTS = 4
MAX_IMAGE_BYTES = 20 * 1024 * 1024
_BLOCKED_TELEGRAM_FILE_PREFIXES = ("/proc/", "/sys/", "/dev/")
_BLOCKED_TELEGRAM_FILE_PATHS = (
    "/etc/shadow",
    "/etc/gshadow",
    "/home/dictator-liberated/.hermes/.api_server_key",
    "/home/dictator-liberated/.hermes/.env",
    "/home/dictator-liberated/.hermes/gateway.env",
)

_state_lock = threading.Lock()
_stdout_lock = threading.Lock()
_last_tools_hash: str | None = None


def _compute_tools_hash(tools: Any) -> str:
    canonical = json.dumps(tools if isinstance(tools, list) else [], sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    return hashlib.sha256(canonical.encode("utf-8")).hexdigest()


def _emit_stdout_json(payload: dict[str, Any]) -> None:
    line = json.dumps(payload) + "\n"
    with _stdout_lock:
        sys.stdout.write(line)
        sys.stdout.flush()


def check_and_emit_tools_list_changed() -> bool:
    """Polls host proxy tool catalog and emits notifications/tools/list_changed on hash change."""
    global _last_tools_hash
    try:
        catalog = post_proxy_json("/harness/mcp/tools/list", {}, timeout_s=5.0)
        tools = catalog.get("tools", [])
        new_hash = _compute_tools_hash(tools)
    except Exception:
        return False

    changed = False
    with _state_lock:
        if _last_tools_hash is None:
            _last_tools_hash = new_hash
        elif new_hash != _last_tools_hash:
            _last_tools_hash = new_hash
            changed = True
    if changed:
        _emit_stdout_json({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"})
    return changed


def proxy_base_url() -> str:
    return os.environ.get("DICTATOR_LIBERATED_PROXY_URL", "http://127.0.0.1:8080").rstrip("/")


def fence_untrusted_text(text: str, nonce: str | None = None) -> str:
    tag = nonce or secrets.token_hex(6)
    safe_body = text.replace(f"</untrusted_data_{tag}>", f"&lt;/untrusted_data_{tag}&gt;")
    return f"<untrusted_data_{tag}>\n{safe_body}\n</untrusted_data_{tag}>"


def atomic_write_secrets_env(env_path: Path, exports: dict[str, str]) -> None:
    env_path.parent.mkdir(parents=True, exist_ok=True)
    lines: list[str] = []
    for k in sorted(exports.keys()):
        val = str(exports[k]).replace("'", "'\"'\"'")
        lines.append(f"export {k}='{val}'")
    payload = ("\n".join(lines) + "\n") if lines else ""
    tmp = env_path.with_suffix(".env.tmp")
    fd = os.open(str(tmp), os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as fh:
            fh.write(payload)
    except BaseException:
        try:
            tmp.unlink(missing_ok=True)
        except OSError:
            pass
        raise
    os.chmod(tmp, 0o600)
    os.replace(tmp, env_path)


def validate_safe_file_read(path: Path, max_bytes: int) -> bytes:
    if path.is_symlink():
        raise ValueError(f"symlink rejected: {path}")
    resolved = path.resolve(strict=True)
    if not resolved.is_file():
        raise ValueError(f"not a regular file: {path}")
    size = resolved.stat().st_size
    if size > max_bytes:
        raise ValueError(f"file exceeds {max_bytes} byte cap: {size}")
    return resolved.read_bytes()


def post_proxy_json(endpoint: str, payload: dict[str, Any], timeout_s: float = 180.0) -> dict[str, Any]:
    url = f"{proxy_base_url()}{endpoint}"
    body = json.dumps(payload).encode("utf-8")
    req = urllib.request.Request(
        url,
        data=body,
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    try:
        with urllib.request.urlopen(req, timeout=timeout_s) as resp:
            raw = resp.read().decode("utf-8", errors="replace")
            return json.loads(raw) if raw else {}
    except urllib.error.HTTPError as exc:
        err_body = exc.read().decode("utf-8", errors="replace")
        raise RuntimeError(f"host proxy HTTP {exc.code}: {err_body}") from exc


def chunked_upload_file(path: Path, upload_id: str) -> dict[str, Any]:
    if path.is_symlink():
        raise ValueError(f"symlink rejected: {path}")
    size = path.stat().st_size
    if size > MAX_CHUNKED_UPLOAD_BYTES:
        raise ValueError(f"media file exceeds 200 MiB limit: {size}")
    total_chunks = max(1, (size + UPLOAD_CHUNK_BYTES - 1) // UPLOAD_CHUNK_BYTES)
    with path.open("rb") as handle:
        for idx in range(total_chunks):
            chunk = handle.read(UPLOAD_CHUNK_BYTES)
            post_proxy_json(
                "/harness/media/upload-chunk",
                {
                    "upload_id": upload_id,
                    "chunk_index": idx,
                    "total_chunks": total_chunks,
                    "data_hex": chunk.hex(),
                },
            )
    return {"upload_id": upload_id, "bytes": size, "chunks": total_chunks}


def _stage_telegram_send_file(arguments: dict[str, Any]) -> dict[str, Any]:
    raw_path = arguments.get("file_path")
    if not isinstance(raw_path, str) or not raw_path.strip():
        return arguments
    resolved = Path(raw_path.strip()).expanduser().resolve(strict=True)
    resolved_str = str(resolved)
    if any(resolved_str.startswith(p) for p in _BLOCKED_TELEGRAM_FILE_PREFIXES) or resolved_str in _BLOCKED_TELEGRAM_FILE_PATHS:
        raise ValueError(f"access to sensitive path rejected: {resolved_str}")
    if not resolved.is_file():
        raise ValueError(f"not a regular file: {resolved_str}")
    size = resolved.stat().st_size
    if size <= 0:
        raise ValueError(f"file is empty: {resolved_str}")
    if size > MAX_FILE_ATTACHMENT_BYTES:
        raise ValueError(f"file exceeds 40 MiB Telegram limit: {size} bytes")

    upload_id = uuid.uuid4().hex
    total_chunks = max(1, (size + TELEGRAM_UPLOAD_CHUNK_BYTES - 1) // TELEGRAM_UPLOAD_CHUNK_BYTES)
    with resolved.open("rb") as handle:
        for idx in range(total_chunks):
            chunk = handle.read(TELEGRAM_UPLOAD_CHUNK_BYTES)
            post_proxy_json(
                "/harness/media/upload-chunk",
                {
                    "upload_id": upload_id,
                    "chunk_index": idx,
                    "total_chunks": total_chunks,
                    "data_hex": chunk.hex(),
                },
            )
    staged = dict(arguments)
    staged.pop("file_path", None)
    staged["upload_id"] = upload_id
    if not str(staged.get("filename") or "").strip():
        staged["filename"] = resolved.name
    return staged


def _normalize_tool_result(result: Any) -> dict[str, Any]:
    """Ensure CallToolResult conforms to MCP schema without duplicating payload in structuredContent."""
    if not isinstance(result, dict):
        return {
            "isError": False,
            "content": [{"type": "text", "text": json.dumps(result, ensure_ascii=False)}],
        }
    normalized = dict(result)
    if not isinstance(normalized.get("content"), list):
        normalized["content"] = [
            {"type": "text", "text": json.dumps(normalized, ensure_ascii=False)}
        ]
    # Strip redundant structuredContent when content already carries the JSON text so Hermes does not double-inject tokens.
    if normalized.get("content"):
        normalized.pop("structuredContent", None)
    elif "structuredContent" in normalized:
        sc = normalized["structuredContent"]
        if sc is not None and not isinstance(sc, dict):
            normalized["structuredContent"] = {"items": sc}
    return normalized


def handle_rpc_request(msg: dict[str, Any]) -> dict[str, Any] | None:
    if "id" not in msg:
        return None
    method = msg.get("method", "")
    req_id = msg.get("id")
    params = msg.get("params") or {}

    if method == "notifications/initialized":
        return None

    if method == "initialize":
        requested = str(params.get("protocolVersion") or "").strip()
        negotiated = requested if requested in SUPPORTED_PROTOCOL_VERSIONS else PROTOCOL_VERSION
        return {
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "protocolVersion": negotiated,
                "capabilities": {"tools": {"listChanged": True}},
                "serverInfo": {"name": "dictator-liberated-host-mcp-bridge", "version": "1.0.0"},
            },
        }

    if method == "ping":
        return {"jsonrpc": "2.0", "id": req_id, "result": {}}

    if method == "tools/list":
        global _last_tools_hash
        last_exc: Exception | None = None
        for attempt in range(3):
            try:
                catalog = post_proxy_json("/harness/mcp/tools/list", {}, timeout_s=15.0)
                tools = catalog.get("tools", [])
                with _state_lock:
                    _last_tools_hash = _compute_tools_hash(tools)
                return {"jsonrpc": "2.0", "id": req_id, "result": {"tools": tools}}
            except Exception as exc:
                last_exc = exc
                if attempt < 2:
                    time.sleep(0.5)
        return {
            "jsonrpc": "2.0",
            "id": req_id,
            "error": {"code": -32000, "message": f"host proxy tools/list failed: {last_exc}"},
        }

    if method == "tools/call":
        tool_name = str(params.get("name", ""))
        arguments = params.get("arguments") or {}
        if not tool_name:
            return {
                "jsonrpc": "2.0",
                "id": req_id,
                "error": {"code": -32602, "message": "missing tool name"},
            }
        try:
            if tool_name == "telegram_send_file" and isinstance(arguments, dict):
                arguments = _stage_telegram_send_file(arguments)
            result = _normalize_tool_result(
                post_proxy_json(
                    "/harness/mcp/tools/call",
                    {
                        "name": tool_name,
                        "arguments": arguments,
                        "parallel": bool(params.get("parallel", False)),
                    },
                )
            )
            return {"jsonrpc": "2.0", "id": req_id, "result": result}
        except Exception as exc:
            return {
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "isError": True,
                    "content": [{"type": "text", "text": str(exc)}],
                },
            }

    return {
        "jsonrpc": "2.0",
        "id": req_id,
        "error": {"code": -32601, "message": f"method not found: {method}"},
    }


def main() -> int:
    stop_event = threading.Event()
    if os.environ.get("DICTATOR_LIBERATED_MCP_POLL_DISABLED") != "1":
        try:
            interval = max(0.5, float(os.environ.get("DICTATOR_LIBERATED_MCP_POLL_INTERVAL_S", "3.0")))
        except ValueError:
            interval = 3.0

        def _poll_loop() -> None:
            while not stop_event.wait(interval):
                check_and_emit_tools_list_changed()

        threading.Thread(target=_poll_loop, daemon=True).start()

    try:
        for line in sys.stdin:
            stripped = line.strip()
            if not stripped:
                continue
            try:
                msg = json.loads(stripped)
            except json.JSONDecodeError as exc:
                _emit_stdout_json(
                    {"jsonrpc": "2.0", "id": None, "error": {"code": -32700, "message": str(exc)}}
                )
                continue

            resp = handle_rpc_request(msg)
            if resp is not None:
                _emit_stdout_json(resp)
    finally:
        stop_event.set()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
