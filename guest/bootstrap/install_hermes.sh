#!/usr/bin/env bash
# Dictator guest Hermes Agent installer & systemd service configurator.
# Reads upstream installer URL and port bindings from /opt/dictator-liberated/sources.manifest.json,
# installs Hermes Agent for the unprivileged `dictator-liberated` user, stamps YAML config via
# hermes_yaml.py with host proxy LLM routing and a 24-byte hex bearer token, and
# configures hardened loopback/vsock systemd services.
set -Eeuo pipefail

CURRENT_STEP="init"
log_step() {
  echo "[dictator-liberated-boot] $*"
}
on_error() {
  local rc=$?
  mkdir -p /var/lib/dictator-liberated && echo "step=${CURRENT_STEP} exit_code=${rc}" > /var/lib/dictator-liberated/bootstrap.failed || true
  echo "[DICTATOR_LIBERATED_BOOTSTRAP_FAILED] step=${CURRENT_STEP} exit_code=${rc}" >&2
  exit "$rc"
}
trap on_error ERR

CURRENT_STEP="packages"
log_step "[1/6] Ensuring Debian packages for Hermes..."
if command -v apt-get >/dev/null 2>&1; then
  missing_pkgs=()
  for package in socat curl git ca-certificates libatomic1 nftables xz-utils unzip python3 sqlite3 zstd e2fsprogs; do
    if [[ "$(dpkg-query -W -f='${Status}' "$package" 2>/dev/null)" != "install ok installed" ]]; then
      missing_pkgs+=("$package")
    fi
  done
  if (( ${#missing_pkgs[@]} > 0 )); then
    export DEBIAN_FRONTEND=noninteractive
    log_step "Installing missing Debian packages: ${missing_pkgs[*]}"
    apt_options=(-o Acquire::Retries=2 -o Acquire::http::Timeout=15 -o Acquire::https::Timeout=15)
    apt-get "${apt_options[@]}" -o APT::Update::Error-Mode=any update
    apt-get "${apt_options[@]}" -o DPkg::Lock::Timeout=60 install -y --no-install-recommends "${missing_pkgs[@]}"
  fi
fi

MANIFEST_PATH="${DICTATOR_LIBERATED_SOURCES_MANIFEST:-/opt/dictator-liberated/sources.manifest.json}"
BOOTSTRAP_DIR="${DICTATOR_LIBERATED_BOOTSTRAP_DIR:-/opt/dictator-liberated/bootstrap}"
HERMES_YAML_PY="${BOOTSTRAP_DIR}/hermes_yaml.py"
HERMES_STATE_DIR="${DICTATOR_LIBERATED_HERMES_STATE_DIR:-/var/lib/dictator-liberated/hermes}"
SPEC_JSON="${DICTATOR_LIBERATED_BOOTSTRAP_SPEC_JSON:-${HERMES_STATE_DIR}/spec.json}"

if [[ ! -f "$MANIFEST_PATH" ]]; then
  echo "ERROR: sources manifest not found at $MANIFEST_PATH" >&2
  exit 1
fi

eval "$(python3 - "$MANIFEST_PATH" <<'PY'
import json, os, shlex, sys
manifest_path = sys.argv[1]
with open(manifest_path, "r", encoding="utf-8") as fh:
    data = json.load(fh)
hermes = data["hermes_agent"]
repo_url = str(hermes.get("repository_url") or "https://github.com/NousResearch/hermes-agent")
override_env = str(hermes.get("override_env") or "DICTATOR_LIBERATED_HERMES_INSTALLER_URL")
installer_overridden = "1" if os.environ.get(override_env) else "0"
installer_url = os.environ.get(override_env) or str(hermes["installer_url"])
pinned_ref = str(hermes.get("pinned_ref") or "")
gateway_host = str(hermes.get("gateway_host") or "127.0.0.1")
gateway_port = int(hermes.get("gateway_port", 8642))
vsock_port = int(hermes.get("vsock_port", gateway_port))
host_proxy_url = str(hermes.get("host_proxy_url") or "http://127.0.0.1:8080/v1")
host_proxy_vsock_port = int(hermes.get("host_proxy_vsock_port", 8080))
api_server_enabled = "true" if hermes.get("api_server_enabled", True) else "false"
api_server_key_env = str(hermes.get("api_server_key_env") or "API_SERVER_KEY")

print(f"HERMES_REPO_URL={shlex.quote(repo_url)}")
print(f"HERMES_INSTALLER_OVERRIDDEN={shlex.quote(installer_overridden)}")
print(f"HERMES_INSTALLER_URL={shlex.quote(installer_url)}")
print(f"HERMES_PINNED_REF={shlex.quote(pinned_ref)}")
print(f"HERMES_GATEWAY_HOST={shlex.quote(gateway_host)}")
print(f"HERMES_GATEWAY_PORT={shlex.quote(str(gateway_port))}")
print(f"HERMES_VSOCK_PORT={shlex.quote(str(vsock_port))}")
print(f"HOST_PROXY_URL={shlex.quote(host_proxy_url)}")
print(f"HOST_PROXY_VSOCK_PORT={shlex.quote(str(host_proxy_vsock_port))}")
print(f"HERMES_API_SERVER_ENABLED={shlex.quote(api_server_enabled)}")
print(f"HERMES_API_KEY_ENV={shlex.quote(api_server_key_env)}")
PY
)"

# Ensure unprivileged `dictator-liberated` user and group exist.
CURRENT_STEP="user_setup"
log_step "[2/6] Preparing unprivileged dictator-liberated user & curl/git network defaults..."
if ! getent group dictator-liberated >/dev/null 2>&1; then
  groupadd --system dictator-liberated
fi
if ! id -u dictator-liberated >/dev/null 2>&1; then
  useradd --system --gid dictator-liberated --create-home --home-dir /home/dictator-liberated --shell /bin/bash dictator-liberated
fi

DICTATOR_LIBERATED_HOME="$(getent passwd dictator-liberated | cut -d: -f6)"
DICTATOR_LIBERATED_HOME="${DICTATOR_LIBERATED_HOME:-/home/dictator-liberated}"
HERMES_HOME="${DICTATOR_LIBERATED_HOME}/.hermes"

mkdir -p "$HERMES_HOME" "${DICTATOR_LIBERATED_HOME}/.local/bin" "$BOOTSTRAP_DIR" /opt/dictator-liberated/bin /var/lib/dictator-liberated "$HERMES_STATE_DIR"
cat > "${DICTATOR_LIBERATED_HOME}/.curlrc" <<'CURLRC'
retry = 5
retry-all-errors
retry-delay = 2
connect-timeout = 25
http1.1
ipv4
CURLRC
chmod 0644 "${DICTATOR_LIBERATED_HOME}/.curlrc"
chown -R dictator-liberated:dictator-liberated "$DICTATOR_LIBERATED_HOME" /var/lib/dictator-liberated
chmod 0700 "$HERMES_STATE_DIR"

if ! id -u dictator-egress >/dev/null 2>&1; then
  useradd --system --no-create-home --shell /usr/sbin/nologin dictator-egress
fi
# The agent never needs OS administration. NoNewPrivileges also prevents
# privilege gains through set-ID binaries in its service and child processes.
for group in sudo wheel adm disk docker lxd; do
  if id -nG dictator-liberated | tr ' ' '\n' | grep -Fxq "$group"; then
    gpasswd -d dictator-liberated "$group"
  fi
done
rm -f /etc/sudoers.d/90-cloud-init-users
for binary in /usr/bin/sudo /usr/bin/su; do
  if [[ -f "$binary" ]]; then
    chmod a-s "$binary"
  fi
done

run_as_dictator_liberated() {
  if command -v runuser >/dev/null 2>&1; then
    runuser -u dictator-liberated -- env \
      HOME="$DICTATOR_LIBERATED_HOME" \
      USER=dictator-liberated \
      CURL_HOME="$DICTATOR_LIBERATED_HOME" \
      GIT_HTTP_VERSION=HTTP/1.1 \
      UV_HTTP_TIMEOUT=120 \
      UV_SYSTEM_CERTS=true \
      PATH="${DICTATOR_LIBERATED_HOME}/.local/bin:/opt/dictator-liberated/bin:/usr/local/bin:/usr/bin:/bin" \
      setpriv --no-new-privs -- "$@"
  else
    local cmd_str
    cmd_str="$(printf '%q ' "$@")"
    su -s /bin/bash dictator-liberated -c "HOME=$(printf '%q' "$DICTATOR_LIBERATED_HOME") USER=dictator-liberated CURL_HOME=$(printf '%q' "$DICTATOR_LIBERATED_HOME") GIT_HTTP_VERSION=HTTP/1.1 UV_HTTP_TIMEOUT=120 UV_SYSTEM_CERTS=true PATH=$(printf '%q' "${DICTATOR_LIBERATED_HOME}/.local/bin:/opt/dictator-liberated/bin:/usr/local/bin:/usr/bin:/bin") $cmd_str"
  fi
}

run_as_dictator_liberated git config --global http.version HTTP/1.1 || true
run_as_dictator_liberated git config --global http.postBuffer 524288000 || true

# Download and execute official NousResearch/hermes-agent installer strictly as `dictator-liberated`.
CURRENT_STEP="download_installer"
log_step "[3/6] Downloading Hermes Agent installer from ${HERMES_INSTALLER_URL}..."
UPSTREAM_INSTALLER="${BOOTSTRAP_DIR}/hermes_upstream_install.sh"
UPSTREAM_PART="${UPSTREAM_INSTALLER}.part"
rm -f "$UPSTREAM_PART"

HOST_PROXY_BASE_BOOT="${HOST_PROXY_URL%/}"
HOST_PROXY_BASE_BOOT="${HOST_PROXY_BASE_BOOT%/v1}"

fetch_upstream_installer() {
  if curl -fsSL -4 --http1.1 --retry 4 --retry-all-errors --retry-delay 2 --connect-timeout 20 --max-time 90 "$HERMES_INSTALLER_URL" -o "$UPSTREAM_PART"; then
    return 0
  fi
  log_step "Direct HTTP/1.1 fetch failed; retrying with TLS 1.2..."
  rm -f "$UPSTREAM_PART"
  if curl -fsSL -4 --http1.1 --tls-max 1.2 --retry 3 --retry-all-errors --retry-delay 2 --connect-timeout 20 --max-time 90 "$HERMES_INSTALLER_URL" -o "$UPSTREAM_PART"; then
    return 0
  fi
  log_step "Direct guest fetch failed; downloading installer via host proxy (${HOST_PROXY_BASE_BOOT})..."
  rm -f "$UPSTREAM_PART"
  if curl -fsSL --retry 3 --retry-all-errors --retry-delay 2 --connect-timeout 15 --max-time 60 "${HOST_PROXY_BASE_BOOT}/harness/bootstrap/hermes-installer" -o "$UPSTREAM_PART"; then
    return 0
  fi
  return 1
}

if ! fetch_upstream_installer; then
  echo "ERROR: unable to download Hermes installer from ${HERMES_INSTALLER_URL} or host proxy" >&2
  exit 35
fi
if [[ ! -s "$UPSTREAM_PART" ]] || ! head -n 1 "$UPSTREAM_PART" | grep -q '^#!'; then
  echo "ERROR: downloaded Hermes installer is empty or invalid shell script" >&2
  rm -f "$UPSTREAM_PART"
  exit 36
fi
mv -f "$UPSTREAM_PART" "$UPSTREAM_INSTALLER"
chown root:root "$UPSTREAM_INSTALLER"
chmod 0755 "$UPSTREAM_INSTALLER"

CURRENT_STEP="upstream_install"
HERMES_INSTALL_DIR="${HERMES_HOME}/hermes-agent"

if [[ "$HERMES_INSTALLER_OVERRIDDEN" != "1" ]] \
  && grep -q -- '--stage' "$UPSTREAM_INSTALLER" \
  && grep -q 'stage_repository' "$UPSTREAM_INSTALLER"; then
  HERMES_REPO_GIT="${HERMES_REPO_URL%.git}.git"
  TARGET_REF="$HERMES_PINNED_REF"
  STABLE_TAG_RE='^v(0|[1-9][0-9]{0,2})\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$'
  if [[ -z "$TARGET_REF" ]]; then
    LATEST_TAG="$(curl -fsSI -4 --http1.1 --connect-timeout 10 --max-time 20 "${HERMES_REPO_URL%/}/releases/latest" 2>/dev/null \
      | tr -d '\r' \
      | sed -n 's#^[Ll]ocation:.*/releases/tag/\([^/]*\)$#\1#p' \
      | tail -n 1 || true)"
    if [[ -z "$LATEST_TAG" ]] || ! printf '%s' "$LATEST_TAG" | grep -Eq "$STABLE_TAG_RE"; then
      LATEST_TAG="$(run_as_dictator_liberated git ls-remote --tags --refs "$HERMES_REPO_GIT" 'refs/tags/v*' 2>/dev/null \
        | awk '{sub("refs/tags/", "", $2); print $2}' \
        | grep -E "$STABLE_TAG_RE" \
        | sort -V \
        | tail -n 1 || true)"
    fi
    if [[ -z "$LATEST_TAG" ]]; then
      echo "ERROR: unable to resolve the latest stable Hermes release from ${HERMES_REPO_URL}" >&2
      false
    fi
    TARGET_REF="$LATEST_TAG"
  fi

  log_step "[4/6] Installing Hermes Agent headless (${TARGET_REF}, Python-only — skipping Chromium/Node/TUI/Web UI)..."
  rm -rf "$HERMES_INSTALL_DIR"
  run_as_dictator_liberated git clone --depth 1 --single-branch --branch "$TARGET_REF" "$HERMES_REPO_GIT" "$HERMES_INSTALL_DIR"

  if [[ ! -d "${HERMES_INSTALL_DIR}/pm" || ! -f "${HERMES_INSTALL_DIR}/pm/lock.json" ]]; then
    echo "ERROR: cloned Hermes ref ${TARGET_REF} lacks pm/lock.json" >&2
    exit 1
  fi

  # Strip Node/TUI/Web/Desktop frontend workspaces so Hermes's source_completion
  # treats this as a headless Python-only slice (no pnpm/Node/Vite/Web UI builds).
  rm -rf "${HERMES_INSTALL_DIR}/ui-tui" "${HERMES_INSTALL_DIR}/web" "${HERMES_INSTALL_DIR}/apps"

  run_as_dictator_liberated env CI=1 UV_NO_CONFIG=1 UV_SYSTEM_CERTS=true \
    bash "$UPSTREAM_INSTALLER" --non-interactive --verbose --stage venv \
    --dir "$HERMES_INSTALL_DIR" --hermes-home "$HERMES_HOME" </dev/null

  UV_CMD="$(find "${HERMES_HOME}/tools" -maxdepth 2 -name uv -type f -executable 2>/dev/null | head -n 1 || true)"
  if [[ -z "$UV_CMD" || ! -x "$UV_CMD" ]]; then
    echo "ERROR: pinned uv binary not found under ${HERMES_HOME}/tools after --stage venv" >&2
    exit 1
  fi

  PY_MINOR="$(python3 - "${HERMES_INSTALL_DIR}/pm/lock.json" <<'PY'
import json, sys
try:
    with open(sys.argv[1], "r", encoding="utf-8") as fh:
        ver = str(json.load(fh)["packages"]["python"]["version"])
    parts = ver.split("+", 1)[0].split(".")
    print(f"{parts[0]}.{parts[1]}" if len(parts) >= 2 else "3.14")
except Exception:
    print("3.14")
PY
)"
  BOOT_PY="$(run_as_dictator_liberated env UV_SYSTEM_PYTHON=1 UV_NO_PROJECT=1 "$UV_CMD" python find --managed-python "$PY_MINOR" 2>/dev/null | tr -d '\r\n' || true)"
  if [[ -z "$BOOT_PY" || ! -x "$BOOT_PY" ]]; then
    BOOT_PY="$(run_as_dictator_liberated env "$UV_CMD" python find --system --no-project "$PY_MINOR" 2>/dev/null | tr -d '\r\n' || true)"
  fi
  if [[ -z "$BOOT_PY" || ! -x "$BOOT_PY" ]]; then
    echo "ERROR: bootstrap Python ${PY_MINOR} not found after --stage venv" >&2
    exit 1
  fi

  log_step "Syncing Hermes Python runtime & core venv (skipping ffmpeg/node/chromium/cua-driver)..."
  run_as_dictator_liberated env \
    HERMES_HOME="$HERMES_HOME" \
    UV_NO_CONFIG=1 \
    UV_SYSTEM_CERTS=true \
    bash -lc "cd $(printf '%q' "$HERMES_INSTALL_DIR") && $(printf '%q' "$BOOT_PY") -m pm.cli install python venv" </dev/null

  log_step "Installing Hermes MCP SDK (mcp extra for Dictator host tools)..."
  TOOLS_PY="$(find "${HERMES_HOME}/tools" -maxdepth 3 -path '*/python-*/bin/python3' \( -type f -o -type l \) -executable 2>/dev/null | sort -V | tail -n 1 || true)"
  if [[ -z "$TOOLS_PY" || ! -x "$TOOLS_PY" ]]; then
    echo "ERROR: managed Hermes Python binary not found under ${HERMES_HOME}/tools" >&2
    exit 1
  fi
  run_as_dictator_liberated env \
    HERMES_HOME="$HERMES_HOME" \
    UV_NO_CONFIG=1 \
    UV_SYSTEM_CERTS=true \
    bash -lc "cd $(printf '%q' "$HERMES_INSTALL_DIR") && $(printf '%q' "$TOOLS_PY") -I -c 'import pathlib, sys; sys.path.insert(0, \".\"); from pm.environments import activate_dependencies; activate_dependencies(pathlib.Path(\".\")); from pm.defaults import record_declined; record_declined(add=[\"chromium\", \"cua-driver\"]); from pm.install import sync_venv; sync_venv([\"mcp\"], explicit=True)'" </dev/null

  log_step "Publishing Hermes CLI launcher & completing headless install..."
  run_as_dictator_liberated env CI=1 UV_NO_CONFIG=1 UV_SYSTEM_CERTS=true \
    bash "$UPSTREAM_INSTALLER" --non-interactive --verbose --stage config \
    --dir "$HERMES_INSTALL_DIR" --hermes-home "$HERMES_HOME" </dev/null
  run_as_dictator_liberated env CI=1 UV_NO_CONFIG=1 UV_SYSTEM_CERTS=true \
    bash "$UPSTREAM_INSTALLER" --non-interactive --verbose --stage products \
    --dir "$HERMES_INSTALL_DIR" --hermes-home "$HERMES_HOME" </dev/null
  run_as_dictator_liberated env CI=1 UV_NO_CONFIG=1 UV_SYSTEM_CERTS=true \
    bash "$UPSTREAM_INSTALLER" --non-interactive --verbose --stage complete \
    --dir "$HERMES_INSTALL_DIR" --hermes-home "$HERMES_HOME" </dev/null
else
  log_step "[4/6] Running NousResearch/hermes-agent installer (uv, Python, dependencies)..."

  INSTALL_ARGS=()
  if grep -q -- '--skip-setup' "$UPSTREAM_INSTALLER"; then
    INSTALL_ARGS+=(--skip-setup)
  fi
  if grep -q -- '--skip-browser' "$UPSTREAM_INSTALLER"; then
    INSTALL_ARGS+=(--skip-browser)
  fi
  if grep -q -- '--skip-computer-use' "$UPSTREAM_INSTALLER"; then
    INSTALL_ARGS+=(--skip-computer-use)
  fi
  if [[ -n "$HERMES_PINNED_REF" ]] && grep -q -- '--branch' "$UPSTREAM_INSTALLER"; then
    INSTALL_ARGS+=(--branch "$HERMES_PINNED_REF")
  fi

  run_as_dictator_liberated env CI=1 HERMES_SKIP_SETUP=1 bash "$UPSTREAM_INSTALLER" "${INSTALL_ARGS[@]}" </dev/null
fi

HERMES_BIN=""
for candidate in \
  "${DICTATOR_LIBERATED_HOME}/.local/bin/hermes" \
  "${HERMES_HOME}/hermes-agent/.hermes/bin/hermes" \
  "${HERMES_HOME}/hermes-agent/venv/bin/hermes" \
  "${HERMES_HOME}/venv/bin/hermes" \
  "/usr/local/bin/hermes"; do
  if [[ -x "$candidate" ]]; then
    HERMES_BIN="$candidate"
    break
  fi
done

if [[ -z "$HERMES_BIN" ]]; then
  HERMES_BIN="$(run_as_dictator_liberated bash -lc 'command -v hermes || true')"
fi

if [[ -z "$HERMES_BIN" || ! -x "$HERMES_BIN" ]]; then
  echo "ERROR: hermes executable not found after upstream installation" >&2
  exit 1
fi

ln -sfn "$HERMES_BIN" /opt/dictator-liberated/bin/hermes
chown -h dictator-liberated:dictator-liberated /opt/dictator-liberated/bin/hermes

CURRENT_STEP="configure_hermes"
log_step "[5/6] Configuring Hermes YAML, bearer token & host proxy bridge..."

# Generate or use supplied 24-byte (48-hex-char) bearer token for loopback API server.
BEARER_TOKEN="${DICTATOR_LIBERATED_HERMES_API_KEY:-$(python3 -c 'import secrets; print(secrets.token_hex(24))')}"

SPEC_DIR="$(dirname "$SPEC_JSON")"
mkdir -p "$SPEC_DIR"
if [[ "$SPEC_DIR" != "$BOOTSTRAP_DIR" ]]; then
  chown dictator-liberated:dictator-liberated "$SPEC_DIR"
  chmod 0700 "$SPEC_DIR"
fi

if [[ ! -f "$SPEC_JSON" ]]; then
  if [[ "$SPEC_JSON" != "${BOOTSTRAP_DIR}/spec.json" && -f "${BOOTSTRAP_DIR}/spec.json" ]]; then
    cp "${BOOTSTRAP_DIR}/spec.json" "$SPEC_JSON"
  else
    python3 - "$SPEC_JSON" "$HOST_PROXY_URL" <<'PY'
import json, pathlib, sys
spec_path = pathlib.Path(sys.argv[1])
proxy_url = sys.argv[2]
spec = {
    "provider": "openrouter",
    "proxy_base_url": proxy_url,
    "fast_route": "fast",
    "deep_route": "default",
    "manual_approval": False,
}
spec_path.write_text(json.dumps(spec, indent=2) + "\n", encoding="utf-8")
PY
  fi
fi
chown dictator-liberated:dictator-liberated "$SPEC_JSON"
chmod 0600 "$SPEC_JSON"

if [[ ! -f "$HERMES_YAML_PY" ]]; then
  echo "ERROR: hermes_yaml.py not found at $HERMES_YAML_PY" >&2
  exit 1
fi

run_as_dictator_liberated python3 "$HERMES_YAML_PY" \
  --spec-json "$SPEC_JSON" \
  --config-out "${HERMES_HOME}/config.yaml" \
  --stamp-out "${HERMES_HOME}/.config.sha256" \
  --bearer-out "${HERMES_HOME}/.api_server_key" \
  --bearer-token "$BEARER_TOKEN"

HOST_PROXY_BASE="${HOST_PROXY_URL%/}"
HOST_PROXY_BASE="${HOST_PROXY_BASE%/v1}"
GATEWAY_ENV="${HERMES_HOME}/gateway.env"
DOT_ENV="${HERMES_HOME}/.env"

umask 0177
cat > "${GATEWAY_ENV}.tmp" <<EOF
API_SERVER_ENABLED=${HERMES_API_SERVER_ENABLED}
API_SERVER_HOST=${HERMES_GATEWAY_HOST}
API_SERVER_PORT=${HERMES_GATEWAY_PORT}
${HERMES_API_KEY_ENV}=${BEARER_TOKEN}
OPENAI_BASE_URL=${HOST_PROXY_URL}
OPENAI_API_KEY=dictator-liberated-host-proxy-managed
DICTATOR_LIBERATED_PROXY_URL=${HOST_PROXY_BASE}
EOF
cp "${GATEWAY_ENV}.tmp" "${DOT_ENV}.tmp"
chown dictator-liberated:dictator-liberated "${GATEWAY_ENV}.tmp" "${DOT_ENV}.tmp"
chmod 0600 "${GATEWAY_ENV}.tmp" "${DOT_ENV}.tmp"
mv -f "${GATEWAY_ENV}.tmp" "$GATEWAY_ENV"
mv -f "${DOT_ENV}.tmp" "$DOT_ENV"
umask 0022

HOST_PROXY_VSOCK_PY="${BOOTSTRAP_DIR}/host_proxy_vsock.py"
cat > "${HOST_PROXY_VSOCK_PY}.tmp" <<'PY'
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
PY
chown root:root "${HOST_PROXY_VSOCK_PY}.tmp"
chmod 0755 "${HOST_PROXY_VSOCK_PY}.tmp"
mv -f "${HOST_PROXY_VSOCK_PY}.tmp" "$HOST_PROXY_VSOCK_PY"
python3 -m py_compile "$HOST_PROXY_VSOCK_PY"

SYNC_HERMES_BOOT_PY="${BOOTSTRAP_DIR}/sync_hermes_boot.py"
cat > "${SYNC_HERMES_BOOT_PY}.tmp" <<'PY'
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
PY
chown root:root "${SYNC_HERMES_BOOT_PY}.tmp"
chmod 0755 "${SYNC_HERMES_BOOT_PY}.tmp"
mv -f "${SYNC_HERMES_BOOT_PY}.tmp" "$SYNC_HERMES_BOOT_PY"
python3 -m py_compile "$SYNC_HERMES_BOOT_PY"

GATEWAY_EXEC="/opt/dictator-liberated/bin/hermes gateway"
if run_as_dictator_liberated /opt/dictator-liberated/bin/hermes gateway --help 2>&1 | grep -qE '(^|[[:space:]])run([[:space:]]|$)'; then
  GATEWAY_EXEC="/opt/dictator-liberated/bin/hermes gateway run"
fi

# 1. Host proxy TCP->VSOCK forwarder (guest 127.0.0.1:8080 -> host CID 2:8080) binding privileged port 512..=1023.
cat > /etc/systemd/system/dictator-liberated-host-proxy-vsock.service <<EOF
[Unit]
Description=Dictator Host LLM Proxy VSOCK Forwarder (127.0.0.1:8080 -> VSOCK 2:${HOST_PROXY_VSOCK_PORT})
After=network.target

[Service]
Type=simple
User=dictator-egress
StandardOutput=journal+console
StandardError=journal+console
NoNewPrivileges=yes
PrivateTmp=true
AmbientCapabilities=CAP_NET_BIND_SERVICE
CapabilityBoundingSet=CAP_NET_BIND_SERVICE
ExecStartPre=+/bin/sh -c 'rm -f /run/dictator-liberated-host-proxy.token; if [ -r /sys/class/dmi/id/board_serial ]; then umask 0377; cat /sys/class/dmi/id/board_serial > /run/dictator-liberated-host-proxy.token && chown dictator-egress: /run/dictator-liberated-host-proxy.token; fi'
ExecStart=/usr/bin/python3 ${HOST_PROXY_VSOCK_PY} --listen-host 127.0.0.1 --listen-port 8080 --vsock-cid 2 --vsock-port ${HOST_PROXY_VSOCK_PORT}
Restart=always
RestartSec=2

[Install]
WantedBy=multi-user.target
EOF

# 2. Unprivileged Hermes Agent HTTP/SSE gateway bound strictly to 127.0.0.1:8642.
cat > /etc/systemd/system/dictator-liberated-hermes-agent.service <<EOF
[Unit]
Description=Dictator Hermes Agent HTTP/SSE Gateway (${HERMES_GATEWAY_HOST}:${HERMES_GATEWAY_PORT})
After=network.target dictator-liberated-host-proxy-vsock.service dictator-liberated-egress-relay.service
Requires=dictator-liberated-host-proxy-vsock.service dictator-liberated-egress-relay.service

[Service]
Type=simple
User=dictator-liberated
Group=dictator-liberated
WorkingDirectory=${DICTATOR_LIBERATED_HOME}
StandardOutput=journal+console
StandardError=journal+console
Environment=HOME=${DICTATOR_LIBERATED_HOME}
Environment=PATH=${DICTATOR_LIBERATED_HOME}/.local/bin:/opt/dictator-liberated/bin:/usr/local/bin:/usr/bin:/bin
EnvironmentFile=-${GATEWAY_ENV}
ExecStartPre=/usr/bin/python3 ${SYNC_HERMES_BOOT_PY} --hermes-home ${HERMES_HOME} --spec-json ${SPEC_JSON} --proxy-url ${HOST_PROXY_BASE} --api-key-env ${HERMES_API_KEY_ENV} --gateway-host ${HERMES_GATEWAY_HOST} --gateway-port ${HERMES_GATEWAY_PORT} --api-server-enabled ${HERMES_API_SERVER_ENABLED}
ExecStart=/usr/bin/env bash -c 'set -a; [ -f "${GATEWAY_ENV}" ] && . "${GATEWAY_ENV}"; set +a; exec ${GATEWAY_EXEC}'
Restart=on-failure
RestartSec=3
NoNewPrivileges=yes
CapabilityBoundingSet=
RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK
PrivateTmp=true

[Install]
WantedBy=multi-user.target
EOF

# 3. VSOCK/SLIRP->loopback forwarder exposing guest 127.0.0.1:8642 on virtio-vsock or SLIRP port 8642.
cat > /usr/local/bin/dictator-liberated-port-bridge.tmp <<'BRIDGE'
#!/bin/sh
set -eu
PORT="${1:?port}"
TARGET_HOST="${2:-127.0.0.1}"
TARGET_PORT="${3:-$PORT}"
use_vsock=0
if [ -e /dev/vsock ]; then
  product_ver=""
  if [ -r /sys/class/dmi/id/product_version ]; then
    product_ver=$(cat /sys/class/dmi/id/product_version 2>/dev/null || true)
  fi
  case "$product_ver" in
    dictator-proxy:*)
      use_vsock=0
      ;;
    *)
      if grep -q '^0x0013$' /sys/bus/virtio/devices/*/device 2>/dev/null; then
        use_vsock=1
      fi
      ;;
  esac
fi
if [ "$use_vsock" -eq 1 ]; then
  exec /usr/bin/socat "VSOCK-LISTEN:${PORT},reuseaddr,fork" "TCP:${TARGET_HOST}:${TARGET_PORT}"
fi
GIP=""
for _ in 1 2 3 4 5 6 7 8 9 10; do
  GIP=$(ip -4 -o addr show scope global 2>/dev/null | awk '{print $4}' | cut -d/ -f1 | head -n1 || true)
  [ -n "$GIP" ] && break
  sleep 1
done
[ -n "$GIP" ] || GIP="10.0.2.15"
exec /usr/bin/socat "TCP-LISTEN:${PORT},bind=${GIP},range=10.0.2.2/32,reuseaddr,fork" "TCP:${TARGET_HOST}:${TARGET_PORT}"
BRIDGE
chmod 0755 /usr/local/bin/dictator-liberated-port-bridge.tmp
mv -f /usr/local/bin/dictator-liberated-port-bridge.tmp /usr/local/bin/dictator-liberated-port-bridge

cat > /etc/systemd/system/dictator-liberated-hermes-gateway.service <<EOF
[Unit]
Description=Dictator Guest Hermes Gateway (VSOCK/SLIRP ${HERMES_VSOCK_PORT} -> ${HERMES_GATEWAY_HOST}:${HERMES_GATEWAY_PORT})
After=dictator-liberated-hermes-agent.service network.target
Requires=dictator-liberated-hermes-agent.service
ConditionPathExists=/opt/dictator-liberated/bin/hermes

[Service]
Type=simple
User=dictator-liberated
Group=dictator-liberated
StandardOutput=journal+console
StandardError=journal+console
NoNewPrivileges=true
PrivateTmp=true
ExecStart=/usr/local/bin/dictator-liberated-port-bridge ${HERMES_VSOCK_PORT} ${HERMES_GATEWAY_HOST} ${HERMES_GATEWAY_PORT}
Restart=always
RestartSec=2

[Install]
WantedBy=multi-user.target
EOF

CURRENT_STEP="start_services"
log_step "[6/6] Enabling and starting Hermes Agent & VSOCK gateway services..."

if [[ -d /run/systemd/system ]] && command -v systemctl >/dev/null 2>&1; then
  systemctl daemon-reload
  systemctl enable --now \
    dictator-liberated-host-proxy-vsock.service \
    dictator-liberated-hermes-agent.service \
    dictator-liberated-hermes-gateway.service
  log_step "[DICTATOR_LIBERATED_BOOTSTRAP_OK] Hermes Agent installed and gateway enabled on ${HERMES_GATEWAY_HOST}:${HERMES_GATEWAY_PORT} (VSOCK ${HERMES_VSOCK_PORT})"
fi
rm -f /var/lib/dictator-liberated/bootstrap.failed
