#!/usr/bin/env python3
"""Pre-start boot sync fetching host Hermes config and bearer token via host proxy."""

from __future__ import annotations

import argparse
import json
import os
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any

BOOTSTRAP_DIR = Path(__file__).resolve().parent
if str(BOOTSTRAP_DIR) not in sys.path:
    sys.path.insert(0, str(BOOTSTRAP_DIR))

import hermes_yaml  # noqa: E402


def _default_state_spec_path() -> Path:
    state_dir = os.environ.get("DICTATOR_LIBERATED_HERMES_STATE_DIR", "/var/lib/dictator-liberated/hermes")
    return Path(state_dir) / "spec.json"


def _legacy_spec_path() -> Path:
    bootstrap_dir = os.environ.get("DICTATOR_LIBERATED_BOOTSTRAP_DIR", str(BOOTSTRAP_DIR))
    return Path(bootstrap_dir) / "spec.json"


def _atomic_write_text(path: Path, content: str, mode: int) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(f".{path.name}.tmp.{os.getpid()}")
    fd = os.open(str(tmp), os.O_WRONLY | os.O_CREAT | os.O_TRUNC, mode)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as fh:
            fh.write(content)
            fh.flush()
            os.fsync(fh.fileno())
    except BaseException:
        try:
            tmp.unlink(missing_ok=True)
        except OSError:
            pass
        raise
    os.chmod(tmp, mode)
    os.replace(tmp, path)


def _load_spec(spec_path: Path, legacy_path: Path) -> dict[str, Any]:
    candidates = [spec_path]
    if legacy_path.resolve(strict=False) != spec_path.resolve(strict=False):
        candidates.append(legacy_path)
    for candidate in candidates:
        if candidate.exists():
            try:
                loaded = json.loads(candidate.read_text(encoding="utf-8"))
                if isinstance(loaded, dict):
                    return loaded
            except (OSError, json.JSONDecodeError):
                continue
    return {}


def _write_spec(spec_path: Path, fallback_path: Path, payload: str) -> None:
    try:
        _atomic_write_text(spec_path, payload, 0o600)
    except PermissionError:
        if spec_path.resolve(strict=False) != fallback_path.resolve(strict=False):
            sys.stderr.write(
                f"sync_hermes_boot: {spec_path} is not writable; falling back to {fallback_path}\n"
            )
            _atomic_write_text(fallback_path, payload, 0o600)
        else:
            raise


def _fetch_boot_config(proxy_base: str, attempts: int = 12, delay_s: float = 0.5) -> dict[str, Any] | None:
    url = os.environ.get("DICTATOR_LIBERATED_HERMES_BOOT_URL", "").strip()
    if not url:
        url = f"{proxy_base.rstrip('/')}/harness/boot/hermes-config"
    for attempt in range(attempts):
        req = urllib.request.Request(url, headers={"Accept": "application/json"}, method="GET")
        try:
            with urllib.request.urlopen(req, timeout=2.0) as resp:
                if resp.status != 200:
                    return None
                raw = resp.read().decode("utf-8", errors="replace")
                parsed = json.loads(raw)
                return parsed if isinstance(parsed, dict) else None
        except urllib.error.HTTPError as exc:
            if exc.code == 404:
                sys.stderr.write("sync_hermes_boot: /harness/boot/hermes-config returned 404; keeping local config\n")
                return None
            if attempt + 1 >= attempts:
                sys.stderr.write(f"sync_hermes_boot: HTTP {exc.code} fetching boot config; keeping local config\n")
                return None
        except (urllib.error.URLError, TimeoutError, OSError, json.JSONDecodeError) as exc:
            if attempt + 1 >= attempts:
                sys.stderr.write(f"sync_hermes_boot: boot config unavailable ({exc}); keeping local config\n")
                return None
        time.sleep(delay_s)
    return None


def main(argv: list[str] | None = None) -> int:
    default_state_spec = _default_state_spec_path()
    default_spec_json = os.environ.get("DICTATOR_LIBERATED_BOOTSTRAP_SPEC_JSON", str(default_state_spec))

    parser = argparse.ArgumentParser(description="Sync Hermes guest config and bearer token from host proxy.")
    parser.add_argument(
        "--hermes-home",
        default=os.environ.get("HERMES_HOME", "/home/dictator-liberated/.hermes"),
    )
    parser.add_argument("--spec-json", default=default_spec_json)
    parser.add_argument(
        "--proxy-url",
        default=os.environ.get("DICTATOR_LIBERATED_PROXY_URL", "http://127.0.0.1:8080"),
    )
    parser.add_argument("--api-key-env", default="API_SERVER_KEY")
    parser.add_argument("--gateway-host", default="127.0.0.1")
    parser.add_argument("--gateway-port", default="8642")
    parser.add_argument("--api-server-enabled", default="true")
    args = parser.parse_args(argv)

    hermes_home = Path(args.hermes_home)
    spec_path = Path(args.spec_json)
    bearer_path = hermes_home / ".api_server_key"
    proxy_base = args.proxy_url.strip().rstrip("/").removesuffix("/v1")

    remote = _fetch_boot_config(proxy_base)
    if not remote:
        return 0

    spec = _load_spec(spec_path, _legacy_spec_path())

    for key in (
        "provider",
        "proxy_base_url",
        "fast_route",
        "deep_route",
        "manual_approval",
        "custom_mcp_servers",
        "retired_mcp_servers",
        "context_length",
        "auto_compact_tokens",
    ):
        if key in remote and remote[key] is not None:
            spec[key] = remote[key]

    if "proxy_base_url" not in spec or not str(spec["proxy_base_url"]).strip():
        spec["proxy_base_url"] = f"{proxy_base}/v1"

    _write_spec(spec_path, default_state_spec, json.dumps(spec, indent=2) + "\n")

    bearer_token = str(remote.get("bearer_token") or "").strip()
    if not bearer_token and bearer_path.exists():
        try:
            bearer_token = bearer_path.read_text(encoding="utf-8").strip()
        except OSError:
            bearer_token = ""

    hermes_yaml.apply_hermes_config(
        hermes_home / "config.yaml",
        hermes_home / ".config.sha256",
        bearer_path,
        spec,
        bearer_token,
    )

    proxy_v1_url = str(spec["proxy_base_url"]).strip().rstrip("/")
    proxy_root_url = proxy_v1_url.removesuffix("/v1")
    env_lines = [
        f"API_SERVER_ENABLED={args.api_server_enabled}",
        f"API_SERVER_HOST={args.gateway_host}",
        f"API_SERVER_PORT={args.gateway_port}",
        f"{args.api_key_env}={bearer_token}",
        f"OPENAI_BASE_URL={proxy_v1_url}",
        "OPENAI_API_KEY=dictator-liberated-host-proxy-managed",
        f"DICTATOR_LIBERATED_PROXY_URL={proxy_root_url}",
    ]
    env_payload = "\n".join(env_lines) + "\n"
    _atomic_write_text(hermes_home / "gateway.env", env_payload, 0o600)
    _atomic_write_text(hermes_home / ".env", env_payload, 0o600)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
