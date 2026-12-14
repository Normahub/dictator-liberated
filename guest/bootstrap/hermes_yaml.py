#!/usr/bin/env python3
# DICTATOR_HERMES_YAML_V2_DYNAMIC_CTX
"""Guest Hermes YAML configuration generator with SHA-256 incremental stamping.

Generates and updates the guest Hermes configuration while keeping real LLM keys strictly
on the host. Skips redundant writes when the non-secret config hash is unchanged, while
always rotating the per-boot 24-byte hex bearer API key.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import subprocess
from pathlib import Path
from typing import Any

DEFAULT_PROXY_BASE_URL = "http://127.0.0.1:8080/v1"
CONTEXT_CHATGPT = 272_000
CONTEXT_DEFAULT = 200_000
COMPACTION_THRESHOLD = 0.25
DEFERRED_MAX_TOOLS = 30
DEFERRED_TOKEN_LIMIT = 12_000
DEFERRED_THRESHOLD = 0.10


def _yaml_scalar(value: Any) -> str:
    if value is None:
        return "null"
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, (int, float)):
        return str(value)
    text = str(value)
    escaped = text.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n")
    return f'"{escaped}"'


def dump_yaml(data: Any, indent: int = 0) -> str:
    """Deterministic pure-Python YAML emitter (no external PyYAML dependency required)."""
    prefix = "  " * indent
    if isinstance(data, dict):
        if not data:
            return "{}"
        lines: list[str] = []
        for k, v in data.items():
            if isinstance(v, (dict, list)) and v:
                lines.append(f"{prefix}{k}:")
                lines.append(dump_yaml(v, indent + 1))
            elif isinstance(v, dict):
                lines.append(f"{prefix}{k}: {{}}")
            elif isinstance(v, list):
                lines.append(f"{prefix}{k}: []")
            else:
                lines.append(f"{prefix}{k}: {_yaml_scalar(v)}")
        return "\n".join(lines)
    if isinstance(data, list):
        if not data:
            return "[]"
        lines = []
        for item in data:
            if isinstance(item, dict) and item:
                first = True
                for k, v in item.items():
                    head = f"{prefix}- " if first else f"{prefix}  "
                    first = False
                    if isinstance(v, (dict, list)) and v:
                        lines.append(f"{head}{k}:")
                        lines.append(dump_yaml(v, indent + 2))
                    else:
                        lines.append(f"{head}{k}: {_yaml_scalar(v)}")
            elif isinstance(item, list):
                lines.append(f"{prefix}-")
                lines.append(dump_yaml(item, indent + 1))
            else:
                lines.append(f"{prefix}- {_yaml_scalar(item)}")
        return "\n".join(lines)
    return f"{prefix}{_yaml_scalar(data)}"


def detect_systemd_user_scope() -> bool:
    """Returns True when `systemd-run --user --scope` is available and functional."""
    if shutil.which("systemd-run") is None:
        return False
    try:
        proc = subprocess.run(
            ["systemd-run", "--user", "--scope", "--quiet", "--", "/bin/true"],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            timeout=3,
            check=False,
        )
        return proc.returncode == 0
    except (OSError, subprocess.SubprocessError):
        return False


def build_cgroup_scoped_command(
    command: list[str],
    *,
    scope_enabled: bool | None = None,
    slice_name: str | None = None,
    memory_max: str | None = None,
) -> list[str]:
    """Wraps a local command in `systemd-run --user --scope` when available, else falls back directly."""
    if not command:
        return []
    use_scope = detect_systemd_user_scope() if scope_enabled is None else bool(scope_enabled)
    if not use_scope:
        return list(command)
    prefix = ["systemd-run", "--user", "--scope", "--quiet"]
    if slice_name and slice_name.strip():
        prefix.append(f"--slice={slice_name.strip()}")
    if memory_max and memory_max.strip():
        prefix.extend(["-p", f"MemoryMax={memory_max.strip()}"])
    prefix.append("--")
    return prefix + list(command)


def build_terminal_config(
    spec: dict[str, Any],
    *,
    cgroup_available: bool | None = None,
) -> dict[str, Any]:
    """Builds the local terminal execution config with optional systemd cgroup scoping."""
    default_cwd = (
        str(spec.get("default_cwd", "/home/dictator-liberated")).strip()
        or "/home/dictator-liberated"
    )
    requested = spec.get("terminal_cgroup_scope")
    if requested is False:
        cgroup_enabled = False
    else:
        cgroup_enabled = (
            detect_systemd_user_scope() if cgroup_available is None else bool(cgroup_available)
        )
    return {
        "cwd": default_cwd,
        "cgroup_scope": {
            "enabled": cgroup_enabled,
            "wrapper": ["systemd-run", "--user", "--scope", "--quiet", "--"]
            if cgroup_enabled
            else [],
            "fallback": "direct",
        },
    }


def build_hermes_config(spec: dict[str, Any]) -> dict[str, Any]:
    """Builds the canonical Hermes guest config dictionary from host bootstrap spec."""
    provider = str(spec.get("provider", "openrouter"))
    approval_mode = "manual" if spec.get("manual_approval", False) else "off"
    retired_servers = set(spec.get("retired_mcp_servers", []))

    mcp_servers: dict[str, Any] = {
        "dictator_liberated_host_bridge": {
            "command": "python3",
            "args": [str(spec.get("mcp_bridge_path", "/opt/dictator-liberated/bootstrap/mcp_stdio_bridge.py"))],
            "env": {
                "DICTATOR_LIBERATED_PROXY_URL": str(spec.get("proxy_base_url", DEFAULT_PROXY_BASE_URL))
                .strip()
                .rstrip("/")
                .removesuffix("/v1"),
            },
        }
    }

    custom_servers = spec.get("custom_mcp_servers", {})
    if isinstance(custom_servers, dict):
        for name, cfg in sorted(custom_servers.items()):
            if name in retired_servers or not isinstance(cfg, dict):
                continue
            raw_url = str(cfg.get("url") or "").strip()
            raw_cmd = str(cfg.get("command") or "").strip()
            transport = str(cfg.get("transport") or "").strip().lower()
            is_http = (
                bool(raw_url)
                or transport in ("streamable-http", "http", "sse")
                or raw_cmd.startswith(("http://", "https://"))
            )
            if is_http:
                effective_url = raw_url or raw_cmd
                if not effective_url:
                    continue
                entry: dict[str, Any] = {"url": effective_url}
                raw_headers = cfg.get("headers")
                if isinstance(raw_headers, dict):
                    headers_dict = {
                        str(k).strip(): str(v)
                        for k, v in raw_headers.items()
                        if str(k).strip()
                    }
                    if headers_dict:
                        entry["headers"] = headers_dict
                mcp_servers[name] = entry
            else:
                merged_env: dict[str, str] = {}
                raw_env = cfg.get("env")
                if isinstance(raw_env, dict):
                    for k, v in raw_env.items():
                        ks = str(k).strip()
                        if ks:
                            merged_env[ks] = str(v)
                for env_key in cfg.get("declared_secrets", []):
                    if env_key in os.environ and env_key not in merged_env:
                        merged_env[env_key] = os.environ[env_key]
                entry = {
                    "command": raw_cmd,
                    "args": cfg.get("args", []),
                }
                if merged_env:
                    entry["env"] = merged_env
                mcp_servers[name] = entry

    proxy_base_url = str(spec.get("proxy_base_url", DEFAULT_PROXY_BASE_URL))
    deep_route = str(spec.get("deep_route", "default")).strip() or "default"
    raw_explicit_ctx = spec.get("context_length")
    explicit_context_length: int | None = None
    if raw_explicit_ctx is not None and not isinstance(raw_explicit_ctx, bool):
        try:
            parsed_ctx = int(raw_explicit_ctx)
            if parsed_ctx > 0:
                explicit_context_length = parsed_ctx
        except (TypeError, ValueError):
            explicit_context_length = None
    fallback_context_length = CONTEXT_CHATGPT if provider == "chatgpt" else CONTEXT_DEFAULT
    effective_context_length = explicit_context_length or fallback_context_length
    if "auto_compact_tokens" in spec and spec.get("auto_compact_tokens") is not None:
        raw_auto_compact = int(spec.get("auto_compact_tokens") or 0)
        if raw_auto_compact <= 0:
            compaction_threshold = 0.99
        else:
            compaction_threshold = round(
                min(0.95, max(0.05, raw_auto_compact / max(1, effective_context_length))),
                4,
            )
    else:
        compaction_threshold = COMPACTION_THRESHOLD

    model_cfg: dict[str, Any] = {
        "default": deep_route,
        "provider": "custom",
        "base_url": proxy_base_url,
        "api_mode": "chat_completions",
        "context_length": effective_context_length,
        "compaction_threshold": compaction_threshold,
    }

    return {
        "proxy": {
            "base_url": proxy_base_url,
            "api_key_placeholder": "dictator-liberated-host-proxy-managed",
            "fast_route": str(spec.get("fast_route", "fast")),
            "deep_route": deep_route,
        },
        "model": model_cfg,
        "approvals": {
            "mode": approval_mode,
            "unattended_mode": "deny" if approval_mode == "manual" else "approve",
            "cron_mode": "deny" if approval_mode == "manual" else "approve",
            "single_query_mode": "deny" if approval_mode == "manual" else "approve",
        },
        "tools": {
            "tool_search": {
                "enabled": "off",
                "defer": [],
            },
            "connectors": {
                "enabled": False,
            },
            "deferred_search": {
                "enabled": False,
                "max_deferred_tools": DEFERRED_MAX_TOOLS,
                "token_limit": DEFERRED_TOKEN_LIMIT,
                "threshold": DEFERRED_THRESHOLD,
            },
            "approval_mode": approval_mode,
        },
        "memory": {
            "memory_enabled": bool(spec.get("memory_enabled", True)),
            "user_profile_enabled": bool(spec.get("user_profile_enabled", True)),
            "memory_char_limit": int(spec.get("memory_char_limit", 2200)),
            "user_char_limit": int(spec.get("user_char_limit", 1375)),
        },
        "model_catalog": {
            "enabled": False,
        },
        "plugins": {
            "auto_update_check_hours": 0,
        },
        "terminal": build_terminal_config(spec),
        "display": {
            "busy_input_mode": str(spec.get("busy_input_mode", "queue")).strip() or "queue",
        },
        "mcp_servers": mcp_servers,
        "retired_mcp_servers": sorted(retired_servers),
    }


def _atomic_write_0600(path: Path, tmp_suffix: str, content: str) -> None:
    tmp = path.with_suffix(tmp_suffix)
    fd = os.open(str(tmp), os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as fh:
            fh.write(content)
    except BaseException:
        try:
            tmp.unlink(missing_ok=True)
        except OSError:
            pass
        raise
    os.chmod(tmp, 0o600)
    os.replace(tmp, path)


def apply_hermes_config(
    config_path: Path,
    stamp_path: Path,
    bearer_path: Path,
    spec: dict[str, Any],
    bearer_token: str,
) -> bool:
    """Applies Hermes YAML config if SHA-256 stamp changed; always updates bearer key atomically."""
    config_path.parent.mkdir(parents=True, exist_ok=True)
    rendered = dump_yaml(build_hermes_config(spec)) + "\n"
    digest = hashlib.sha256(rendered.encode("utf-8")).hexdigest()

    prev_digest = stamp_path.read_text(encoding="utf-8").strip() if stamp_path.exists() else ""
    wrote_yaml = False
    if prev_digest != digest or not config_path.exists():
        _atomic_write_0600(config_path, ".yaml.tmp", rendered)
        _atomic_write_0600(stamp_path, ".sha256.tmp", digest + "\n")
        wrote_yaml = True

    if bearer_token:
        _atomic_write_0600(bearer_path, ".token.tmp", bearer_token.strip() + "\n")

    return wrote_yaml


def main() -> int:
    parser = argparse.ArgumentParser(description="Generate stamped Hermes guest YAML configuration.")
    parser.add_argument("--spec-json", required=True, help="Path to JSON bootstrap specification")
    parser.add_argument("--config-out", required=True, help="Destination Hermes YAML path")
    parser.add_argument("--stamp-out", required=True, help="SHA-256 stamp file path")
    parser.add_argument("--bearer-out", required=True, help="Per-boot bearer token output path")
    parser.add_argument("--bearer-token", default="", help="Per-boot 24-byte hex bearer token")
    args = parser.parse_args()

    spec = json.loads(Path(args.spec_json).read_text(encoding="utf-8"))
    changed = apply_hermes_config(
        Path(args.config_out),
        Path(args.stamp_out),
        Path(args.bearer_out),
        spec,
        args.bearer_token,
    )
    print(json.dumps({"ok": True, "yaml_updated": changed}))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
