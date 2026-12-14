#!/usr/bin/env bash
# Dictator guest Whisper (faster-whisper) installer.
# Reads all upstream package and model URLs from /opt/dictator-liberated/sources.manifest.json.
set -euo pipefail

MANIFEST_PATH="${DICTATOR_LIBERATED_SOURCES_MANIFEST:-/opt/dictator-liberated/sources.manifest.json}"
MODEL_VARIANT="${DICTATOR_LIBERATED_WHISPER_MODEL:-base}"
INSTALL_ROOT="/opt/dictator-liberated/whisper"
PLUGIN_SRC_DIR="${DICTATOR_LIBERATED_PLUGIN_SRC_DIR:-/opt/dictator-liberated/plugins}"
FORCE_REINSTALL=0

for arg in "$@"; do
  case "$arg" in
    --force|-f)
      FORCE_REINSTALL=1
      ;;
  esac
done

if [[ ! -f "$MANIFEST_PATH" ]]; then
  echo "ERROR: sources manifest not found at $MANIFEST_PATH" >&2
  exit 1
fi

eval "$(python3 - "$MANIFEST_PATH" "$MODEL_VARIANT" <<'PY'
import json, shlex, sys
manifest_path, variant = sys.argv[1], sys.argv[2]
with open(manifest_path, "r", encoding="utf-8") as fh:
    data = json.load(fh)
whisper = data["stt_engines"]["whisper"]
port = int(whisper["vsock_port"])
pkgs = whisper.get("pip_packages")
if not pkgs:
    pypi_pkg = whisper.get("pypi_package") or "faster-whisper"
    pkgs = [pypi_pkg]
compute_type = str(whisper.get("compute_type") or "int8")

candidates = []
if isinstance(whisper.get("default_model"), dict):
    candidates.append(whisper["default_model"])
for entry in whisper.get("optional_models", []):
    if isinstance(entry, dict):
        candidates.append(entry)

variant_norm = variant.strip()
selected_model = None
for entry in candidates:
    model_id = str(entry.get("id", "")).strip()
    short_name = model_id.rsplit("/", 1)[-1]
    if (
        variant_norm == model_id
        or variant_norm == short_name
        or short_name == f"faster-whisper-{variant_norm}"
    ):
        selected_model = entry
        break

if selected_model is None and isinstance(whisper.get("models"), dict):
    selected_model = whisper["models"].get(variant_norm)

if not isinstance(selected_model, dict):
    raise SystemExit(f"Unknown whisper model variant: {variant}")

raw_files = selected_model["files"]
if isinstance(raw_files, dict):
    files = [str(u) for u in raw_files.values() if isinstance(u, str) and u]
elif isinstance(raw_files, list):
    files = [str(u) for u in raw_files if isinstance(u, str) and u]
else:
    raise SystemExit(f"Invalid files schema for whisper model variant: {variant}")

if not files:
    raise SystemExit(f"No model files found for whisper model variant: {variant}")

print(f"WHISPER_PORT={shlex.quote(str(port))}")
print(f"WHISPER_COMPUTE_TYPE={shlex.quote(compute_type)}")
print(f"WHISPER_PIP_PKGS=({' '.join(shlex.quote(p) for p in pkgs)})")
print(f"WHISPER_FILE_URLS=({' '.join(shlex.quote(u) for u in files)})")
PY
)"

MODEL_DIR="${INSTALL_ROOT}/models/${MODEL_VARIANT}"
VENV_DIR="${INSTALL_ROOT}/venv"

if [[ "$FORCE_REINSTALL" -eq 0 ]] \
  && [[ -x "${VENV_DIR}/bin/python" ]] \
  && [[ -s "${INSTALL_ROOT}/whisper_server.py" ]] \
  && "${VENV_DIR}/bin/python" -c "import importlib.util, sys; sys.exit(0 if importlib.util.find_spec('faster_whisper') else 1)" >/dev/null 2>&1; then
  all_models_present=1
  for url in "${WHISPER_FILE_URLS[@]}"; do
    fname="$(basename "${url%%\?*}")"
    dest="${MODEL_DIR}/${fname}"
    if [[ ! -f "$dest" || ! -s "$dest" ]]; then
      all_models_present=0
      break
    fi
  done
  units_ready=1
  if [[ -f "${PLUGIN_SRC_DIR}/whisper_server.py" ]] && ! cmp -s "${PLUGIN_SRC_DIR}/whisper_server.py" "${INSTALL_ROOT}/whisper_server.py"; then
    units_ready=0
  fi
  if [[ -d /run/systemd/system ]] && command -v systemctl >/dev/null 2>&1; then
    if [[ ! -f /etc/systemd/system/dictator-liberated-whisper.service || ! -f /etc/systemd/system/dictator-liberated-whisper-vsock.service ]]; then
      units_ready=0
    elif ! grep -Fq "Environment=DICTATOR_LIBERATED_WHISPER_MODEL_DIR=${MODEL_DIR}" /etc/systemd/system/dictator-liberated-whisper.service; then
      units_ready=0
    fi
  fi
  if [[ "$all_models_present" -eq 1 && "$units_ready" -eq 1 ]]; then
    echo "[whisper] Whisper (${MODEL_VARIANT}) is already installed at ${INSTALL_ROOT}; ensuring systemd services are enabled and running (pass --force to reinstall)."
    if [[ -d /run/systemd/system ]] && command -v systemctl >/dev/null 2>&1; then
      systemctl enable dictator-liberated-whisper.service dictator-liberated-whisper-vsock.service >/dev/null 2>&1 || true
      systemctl is-active --quiet dictator-liberated-whisper.service || systemctl start dictator-liberated-whisper.service
      systemctl is-active --quiet dictator-liberated-whisper-vsock.service || systemctl start dictator-liberated-whisper-vsock.service
    fi
    mkdir -p /opt/dictator-liberated/plugins
    date -u +"%Y-%m-%dT%H:%M:%SZ" > /opt/dictator-liberated/plugins/whisper.installed
    exit 0
  fi
fi

wait_for_apt_locks() {
  if ! command -v python3 >/dev/null 2>&1; then
    return 0
  fi
  python3 - <<'PY'
import fcntl, os, time
locks = ("/var/lib/dpkg/lock-frontend", "/var/lib/dpkg/lock", "/var/lib/apt/lists/lock")
deadline = time.monotonic() + 180.0
last_log = 0.0
while True:
    busy = None
    for path in locks:
        if not os.path.exists(path):
            continue
        try:
            fd = os.open(path, os.O_RDWR)
        except OSError:
            continue
        try:
            fcntl.lockf(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            busy = path
        except OSError:
            pass
        finally:
            os.close(fd)
        if busy:
            break
    if not busy or time.monotonic() >= deadline:
        break
    now = time.monotonic()
    if last_log == 0.0 or (now - last_log) >= 10.0:
        print(f"[whisper] Waiting for package lock ({busy})...", flush=True)
        last_log = now
    time.sleep(2)
PY
}

if command -v apt-get >/dev/null 2>&1; then
  export DEBIAN_FRONTEND=noninteractive
  wait_for_apt_locks
  dpkg --configure -a >/dev/null 2>&1 || true
  echo "[whisper] Updating apt package index..."
  apt-get -o DPkg::Lock::Timeout=180 update -qq
  echo "[whisper] Installing system dependencies (python3-venv, python3-pip, ffmpeg)..."
  apt-get -o DPkg::Lock::Timeout=180 install -y --no-install-recommends python3-venv python3-pip ffmpeg curl socat ca-certificates
fi

mkdir -p "$MODEL_DIR" "$VENV_DIR" /run/dictator-liberated-whisper

if [[ ! -x "${VENV_DIR}/bin/python" ]]; then
  echo "[whisper] Creating Python virtual environment..."
  python3 -m venv "$VENV_DIR"
fi

echo "[whisper] Installing Python dependencies (${WHISPER_PIP_PKGS[*]})..."
"${VENV_DIR}/bin/pip" install --no-cache-dir --upgrade pip
"${VENV_DIR}/bin/pip" install --no-cache-dir "${WHISPER_PIP_PKGS[@]}"

for url in "${WHISPER_FILE_URLS[@]}"; do
  fname="$(basename "${url%%\?*}")"
  dest="${MODEL_DIR}/${fname}"
  part="${dest}.part"
  if [[ -f "$dest" && -s "$dest" ]]; then
    echo "Cached model file already present: ${dest}"
    continue
  fi
  echo "Downloading ${url} -> ${dest}"
  rm -f "$part"
  curl -fsSL --retry 3 --retry-delay 2 --connect-timeout 30 "$url" -o "$part"
  mv -f "$part" "$dest"
done

echo "[whisper] Configuring Whisper systemd service..."

if [[ -f "${PLUGIN_SRC_DIR}/whisper_server.py" ]]; then
  install -m 0755 "${PLUGIN_SRC_DIR}/whisper_server.py" "${INSTALL_ROOT}/whisper_server.py"
fi

SERVICE_USER="root"
if id -u dictator-liberated >/dev/null 2>&1; then
  SERVICE_USER="dictator-liberated"
  chown -R dictator-liberated:dictator-liberated "$INSTALL_ROOT" /run/dictator-liberated-whisper
fi

cat > /etc/systemd/system/dictator-liberated-whisper.service <<EOF
[Unit]
Description=Dictator Local Whisper STT Daemon (faster-whisper)
After=network.target

[Service]
Type=simple
User=${SERVICE_USER}
RuntimeDirectory=dictator-liberated-whisper
Environment=DICTATOR_LIBERATED_WHISPER_HOST=127.0.0.1
Environment=DICTATOR_LIBERATED_WHISPER_PORT=${WHISPER_PORT}
Environment=DICTATOR_LIBERATED_WHISPER_MODEL_DIR=${MODEL_DIR}
Environment=DICTATOR_LIBERATED_WHISPER_COMPUTE_TYPE=${WHISPER_COMPUTE_TYPE}
Environment=DICTATOR_LIBERATED_WHISPER_MAX_BYTES=26214400
Environment=DICTATOR_LIBERATED_WHISPER_TIMEOUT_SECS=180
ExecStart=${VENV_DIR}/bin/python ${INSTALL_ROOT}/whisper_server.py
Restart=on-failure
RestartSec=3
MemoryMax=2800M
NoNewPrivileges=true
PrivateTmp=true

[Install]
WantedBy=multi-user.target
EOF

if [[ ! -x /usr/local/bin/dictator-liberated-port-bridge ]]; then
  cat > /usr/local/bin/dictator-liberated-port-bridge <<'BRIDGE'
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
  chmod 0755 /usr/local/bin/dictator-liberated-port-bridge
fi

cat > /etc/systemd/system/dictator-liberated-whisper-vsock.service <<EOF
[Unit]
Description=Dictator Whisper VSOCK/SLIRP Forwarder (port ${WHISPER_PORT})
After=dictator-liberated-whisper.service network.target
Requires=dictator-liberated-whisper.service

[Service]
Type=simple
ExecStart=/usr/local/bin/dictator-liberated-port-bridge ${WHISPER_PORT} 127.0.0.1 ${WHISPER_PORT}
Restart=always
RestartSec=2

[Install]
WantedBy=multi-user.target
EOF

if [[ -d /run/systemd/system ]] && command -v systemctl >/dev/null 2>&1; then
  systemctl daemon-reload
  systemctl enable dictator-liberated-whisper.service dictator-liberated-whisper-vsock.service
  systemctl restart dictator-liberated-whisper.service dictator-liberated-whisper-vsock.service
  for _ in $(seq 1 30); do
    if curl -fsS "http://127.0.0.1:${WHISPER_PORT}/health" >/dev/null 2>&1; then
      mkdir -p /opt/dictator-liberated/plugins
      date -u +"%Y-%m-%dT%H:%M:%SZ" > /opt/dictator-liberated/plugins/whisper.installed
      echo "Dictator Whisper daemon is healthy on port ${WHISPER_PORT}"
      exit 0
    fi
    sleep 1
  done
  echo "WARNING: dictator-liberated-whisper.service started but /health did not respond within 30s" >&2
fi
