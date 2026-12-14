#!/usr/bin/env python3
"""The 3 Guest Core Plugins (Ch 9.3 & Ch 11.11):

1. Outbound LLM Request-Context Projection Middleware (96 KiB / 98,304-byte current-turn budget,
   deterministic folding placeholders & 20-hex receipt restoration).
2. Pre-Tool-Call Guard Hook (210-second timeout, SHA-256 verified on boot).
3. Host-Proxied Web Search/Fetch Backend (active only when VM internet is enabled).
"""

from __future__ import annotations

import copy
import hashlib
import json
import os
import re
import secrets
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any

CURRENT_TURN_BUDGET_BYTES = 96 * 1024  # 98,304 bytes
PRE_TOOL_TIMEOUT_SECS = 210
TOOL_BATCH_FOLD_THRESHOLD = 1024
ASSISTANT_FOLD_THRESHOLD = 2000
USER_MEDIA_FOLD_THRESHOLD = 2000
SAFE_PREVIEW_CHARS = 240
CORE_WIDGET_TOOLS = frozenset(
    {
        "widget_create",
        "widget_update",
        "widget_send_file",
        "widget_expand_history",
    }
)
OFFLINE_READONLY_ALLOWLIST = frozenset({"read_file", "list_dir", "search_files", "view_file"})
RECEIPT_RE = re.compile(r"\b([0-9a-f]{20})\b")
RESTRICTED_MARKER = "DICTATOR_LIBERATED_RESTRICTED_TOOLS"


def _json_bytes_len(obj: Any) -> int:
    return len(json.dumps(obj, separators=(",", ":"), ensure_ascii=False).encode("utf-8"))


def _receipt_hash(payload: Any) -> str:
    raw = json.dumps(payload, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode(
        "utf-8"
    )
    return hashlib.sha256(raw).hexdigest()[:20]


def _should_bypass_projection(request: dict[str, Any]) -> bool:
    tool_choice = request.get("tool_choice")
    if tool_choice is not None and tool_choice != "auto":
        return True

    tools = request.get("tools") or []
    tool_names = {
        t.get("function", {}).get("name") or t.get("name")
        for t in tools
        if isinstance(t, dict)
    }
    if "widget_expand_history" not in tool_names and "history_expansion" not in tool_names:
        return True

    messages = request.get("messages") or []
    for msg in messages:
        if isinstance(msg, dict) and msg.get("role") == "user":
            content = msg.get("content", "")
            if isinstance(content, str) and RESTRICTED_MARKER in content:
                return True

    if messages and isinstance(messages[-1], dict) and messages[-1].get("role") == "user":
        last_text = str(messages[-1].get("content", "")).lower()
        if "compact" in last_text and "conversation" in last_text:
            return True

    return False


def _compact_catalog_and_skills(request: dict[str, Any]) -> None:
    tools = request.get("tools")
    if not isinstance(tools, list):
        return
    tool_names = {
        t.get("function", {}).get("name") or t.get("name")
        for t in tools
        if isinstance(t, dict)
    }
    has_bridge_search = {"mcp_search_tools", "mcp_describe_tool", "mcp_call_tool"}.issubset(
        tool_names
    )
    if has_bridge_search:
        for t in tools:
            fn = t.get("function") if isinstance(t, dict) else None
            if isinstance(fn, dict) and fn.get("name") == "mcp_search_tools":
                desc = str(fn.get("description", ""))
                opening = desc.splitlines()[0] if desc else "Search deferred MCP tools."
                fn["description"] = f"{opening} Use mcp_search_tools + mcp_describe_tool to inspect schemas."

    has_skill_tools = (
        {"list_skills", "view_skill"}.issubset(tool_names)
        or {"skills_list", "skill_view"}.issubset(tool_names)
    )
    if has_skill_tools:
        for msg in request.get("messages") or []:
            if isinstance(msg, dict) and msg.get("role") == "system":
                content = msg.get("content")
                if isinstance(content, str) and "<available_skills>" in content:
                    msg["content"] = re.sub(
                        r"<available_skills>.*?</available_skills>",
                        "<available_skills>Use list_skills and view_skill to read skills.</available_skills>",
                        content,
                        flags=re.DOTALL,
                    )


def project_outbound_llm_request(request: dict[str, Any]) -> dict[str, Any]:
    """Plugin 1: Outbound LLM Request-Context Projection Middleware (Ch 11.11)."""
    out = copy.deepcopy(request)
    if _should_bypass_projection(out):
        return out

    _compact_catalog_and_skills(out)
    messages: list[dict[str, Any]] = out.get("messages") or []
    if not messages:
        return out

    # Locate boundary of the current (trailing) turn: last user message onwards.
    last_user_idx = 0
    for idx, msg in enumerate(messages):
        if isinstance(msg, dict) and msg.get("role") == "user":
            last_user_idx = idx

    # Collect verified 20-hex history expansion receipts from trailing turn.
    restored_receipts: set[str] = set()
    for msg in messages[last_user_idx:]:
        restored_receipts.update(RECEIPT_RE.findall(json.dumps(msg, ensure_ascii=False)))

    # Fold prior turns deterministically unless restored by receipt.
    for idx in range(0, last_user_idx):
        msg = messages[idx]
        if not isinstance(msg, dict):
            continue
        role = msg.get("role")
        if role == "system":
            continue
        receipt = _receipt_hash(msg)
        if receipt in restored_receipts:
            continue

        byte_len = _json_bytes_len(msg)
        if role == "tool" and byte_len > TOOL_BATCH_FOLD_THRESHOLD:
            msg["content"] = f"[folded tool output ref={receipt} bytes={byte_len}]"
        elif role == "assistant" and byte_len > ASSISTANT_FOLD_THRESHOLD:
            preview = str(msg.get("content", ""))[:SAFE_PREVIEW_CHARS]
            msg["content"] = f"{preview}... [folded assistant turn ref={receipt} bytes={byte_len}]"
            msg.pop("tool_calls", None)
        elif role == "user" and isinstance(msg.get("content"), list) and byte_len > USER_MEDIA_FOLD_THRESHOLD:
            msg["content"] = f"[folded multipart media ref={receipt} bytes={byte_len}]"

    # Enforce 96 KiB (98,304-byte) current-turn budget by annotating older non-tail batches.
    tail_messages = messages[last_user_idx:]
    current_bytes = _json_bytes_len(tail_messages)
    if current_bytes > CURRENT_TURN_BUDGET_BYTES:
        folding_descriptors: list[dict[str, Any]] = []
        # Pass 1: older non-tail tool batches > 1,024B; Pass 2: > 8,192B.
        for threshold in (TOOL_BATCH_FOLD_THRESHOLD, 8192):
            for offset in range(0, max(0, len(tail_messages) - 1)):
                if current_bytes <= CURRENT_TURN_BUDGET_BYTES:
                    break
                m = tail_messages[offset]
                if not isinstance(m, dict) or m.get("role") != "tool":
                    continue
                sz = _json_bytes_len(m)
                if sz > threshold:
                    ref = _receipt_hash(m)
                    folding_descriptors.append({"index": last_user_idx + offset, "ref": ref, "bytes": sz})
                    m["content"] = f"[folded current-turn tool ref={ref} bytes={sz}]"
                    current_bytes = _json_bytes_len(tail_messages)
        if folding_descriptors:
            out["x_dictator_liberated_folding_descriptors"] = folding_descriptors

    return out


class PreToolCallGuardHook:
    """Plugin 2: Pre-Tool-Call Guard Hook (210s timeout, SHA-256 verified on boot)."""

    def __init__(self, proxy_url: str | None = None, expected_sha256: str | None = None) -> None:
        self.proxy_url = (
            proxy_url or os.environ.get("DICTATOR_LIBERATED_PROXY_URL", "http://127.0.0.1:8080")
        ).rstrip("/")
        self.expected_sha256 = expected_sha256

    def verify_self_integrity(self) -> bool:
        if not self.expected_sha256:
            return True
        digest = hashlib.sha256(Path(__file__).read_bytes()).hexdigest()
        return digest == self.expected_sha256.lower()

    def authorize_tool_call(self, tool_name: str, arguments: dict[str, Any], is_harness_tool: bool) -> dict[str, Any]:
        if is_harness_tool or tool_name in CORE_WIDGET_TOOLS:
            return {"allowed": True, "ticket": "harness"}

        payload = json.dumps({"tool": tool_name, "arguments": arguments}).encode("utf-8")
        req = urllib.request.Request(
            f"{self.proxy_url}/harness/builtin/precheck",
            data=payload,
            headers={"Content-Type": "application/json"},
            method="POST",
        )
        try:
            with urllib.request.urlopen(req, timeout=PRE_TOOL_TIMEOUT_SECS) as resp:
                data = json.loads(resp.read().decode("utf-8"))
                allowed = bool(data.get("allow", data.get("allowed", False)))
                if not allowed:
                    return {"allowed": False, "reason": data.get("reason", "denied by host gate")}
                return {"allowed": True, "ticket": data.get("ticket", "")}
        except urllib.error.HTTPError as exc:
            # Explicit HTTP denial (403/401/500) MUST fail closed and NEVER fall through to allowlist.
            return {"allowed": False, "reason": f"host built-in gate denied with HTTP {exc.code}"}
        except (urllib.error.URLError, TimeoutError, json.JSONDecodeError) as exc:
            if tool_name in OFFLINE_READONLY_ALLOWLIST:
                return {"allowed": True, "ticket": "offline-readonly-allowlist"}
            return {"allowed": False, "reason": f"host built-in gate unreachable: {exc}"}


class HostProxiedWebBackend:
    """Plugin 3: Host-Proxied Web Search & Fetch Backend (active only when VM internet is on)."""

    def __init__(self, internet_enabled: bool, proxy_url: str | None = None) -> None:
        self.internet_enabled = internet_enabled
        self.proxy_url = (
            proxy_url or os.environ.get("DICTATOR_LIBERATED_PROXY_URL", "http://127.0.0.1:8080")
        ).rstrip("/")

    @staticmethod
    def fence_web_result(text: str) -> str:
        tag = secrets.token_hex(6)
        cleaned = text.replace(f"</web_content_{tag}>", f"&lt;/web_content_{tag}&gt;")
        return f"<web_content_{tag}>\n{cleaned}\n</web_content_{tag}>"

    def search(self, query: str, max_results: int = 5) -> dict[str, Any]:
        if not self.internet_enabled:
            return {"error": "VM internet access is disabled"}
        req = urllib.request.Request(
            f"{self.proxy_url}/harness/web/search",
            data=json.dumps({"query": query, "max_results": max_results}).encode("utf-8"),
            headers={"Content-Type": "application/json"},
            method="POST",
        )
        with urllib.request.urlopen(req, timeout=60) as resp:
            data = json.loads(resp.read().decode("utf-8"))
        for item in data.get("results", []):
            for field in ("title", "snippet"):
                if field in item and isinstance(item[field], str):
                    item[field] = self.fence_web_result(item[field])
        return data

    def fetch(self, url: str) -> dict[str, Any]:
        if not self.internet_enabled:
            return {"error": "VM internet access is disabled"}
        req = urllib.request.Request(
            f"{self.proxy_url}/harness/web/fetch",
            data=json.dumps({"url": url}).encode("utf-8"),
            headers={"Content-Type": "application/json"},
            method="POST",
        )
        with urllib.request.urlopen(req, timeout=60) as resp:
            data = json.loads(resp.read().decode("utf-8"))
        if isinstance(data.get("text"), str):
            data["text"] = self.fence_web_result(data["text"])
        return data
