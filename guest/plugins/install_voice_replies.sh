#!/usr/bin/env bash
# Dictator guest Voice Replies (Piper TTS neural voice synthesis) installer.
set -euo pipefail

export DEBIAN_FRONTEND=noninteractive
mkdir -p /opt/dictator-liberated/plugins

PIPER_ROOT="/opt/dictator-liberated/piper"
PIPER_VENV="${PIPER_ROOT}/venv"
PIPER_VOICES="${PIPER_ROOT}/voices"
VOICES_BASE_URL="https://huggingface.co/rhasspy/piper-voices/resolve/main"
EN_VOICE="en_US-lessac-medium"
RU_VOICE="ru_RU-dmitri-medium"
FORCE_REINSTALL=0

for arg in "$@"; do
  case "$arg" in
    --force|-f)
      FORCE_REINSTALL=1
      ;;
  esac
done

mark_installed() {
  date -u +"%Y-%m-%dT%H:%M:%SZ" >"/opt/dictator-liberated/plugins/${1}.installed"
}

run_smoke_check() {
  local smoke_cmd='tmp_wav=$(mktemp /tmp/piper-smoke-XXXXXX.wav)
trap "rm -f \"$tmp_wav\"" EXIT
printf "Dictator voice ready.\n" | /usr/local/bin/piper --model /opt/dictator-liberated/piper/voices/en_US-lessac-medium.onnx --output_file "$tmp_wav"
python3 - "$tmp_wav" <<"PY"
import pathlib, sys
data = pathlib.Path(sys.argv[1]).read_bytes()
assert len(data) > 4096, f"wav too small: {len(data)}"
assert data[:4] == b"RIFF" and data[8:12] == b"WAVE", "invalid RIFF/WAVE header"
PY'
  if id -u dictator-liberated >/dev/null 2>&1; then
    runuser -u dictator-liberated -- bash -euo pipefail -c "${smoke_cmd}" </dev/null
  else
    bash -euo pipefail -c "${smoke_cmd}" </dev/null
  fi
}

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
        print(f"[apt] Waiting for package lock ({busy})...", flush=True)
        last_log = now
    time.sleep(2)
PY
}

download_atomic() {
  local url="$1"
  local dest="$2"
  local tmp="${dest}.tmp.$$"
  rm -f "$tmp"
  curl -fsSL --retry 3 --retry-delay 2 --connect-timeout 20 -o "$tmp" "$url"
  test -s "$tmp"
  mv -f "$tmp" "$dest"
}

if [[ "$FORCE_REINSTALL" -eq 0 ]] \
  && [[ -x /usr/local/bin/piper ]] \
  && [[ -s "${PIPER_VOICES}/${EN_VOICE}.onnx" ]] \
  && [[ -s "${PIPER_VOICES}/${RU_VOICE}.onnx" ]] \
  && run_smoke_check >/dev/null 2>&1; then
  echo "[voice-replies] Piper TTS is already installed at ${PIPER_ROOT}."
  mark_installed voice-replies
  exit 0
fi

wait_for_apt_locks
dpkg --configure -a >/dev/null 2>&1 || true
apt-get -o DPkg::Lock::Timeout=180 update -y
apt-get -o DPkg::Lock::Timeout=180 install -y --no-install-recommends \
  python3-venv ca-certificates curl ffmpeg libsndfile1

mkdir -p "${PIPER_ROOT}" "${PIPER_VOICES}"
if [[ ! -x "${PIPER_VENV}/bin/python" ]]; then
  python3 -m venv "${PIPER_VENV}"
fi

"${PIPER_VENV}/bin/pip" install --no-cache-dir --upgrade pip
"${PIPER_VENV}/bin/pip" install --no-cache-dir piper-tts

if [[ "$FORCE_REINSTALL" -eq 1 || ! -s "${PIPER_VOICES}/${EN_VOICE}.onnx" ]]; then
  download_atomic "${VOICES_BASE_URL}/en/en_US/lessac/medium/${EN_VOICE}.onnx" "${PIPER_VOICES}/${EN_VOICE}.onnx"
fi
if [[ "$FORCE_REINSTALL" -eq 1 || ! -s "${PIPER_VOICES}/${EN_VOICE}.onnx.json" ]]; then
  download_atomic "${VOICES_BASE_URL}/en/en_US/lessac/medium/${EN_VOICE}.onnx.json" "${PIPER_VOICES}/${EN_VOICE}.onnx.json"
fi
if [[ "$FORCE_REINSTALL" -eq 1 || ! -s "${PIPER_VOICES}/${RU_VOICE}.onnx" ]]; then
  download_atomic "${VOICES_BASE_URL}/ru/ru_RU/dmitri/medium/${RU_VOICE}.onnx" "${PIPER_VOICES}/${RU_VOICE}.onnx"
fi
if [[ "$FORCE_REINSTALL" -eq 1 || ! -s "${PIPER_VOICES}/${RU_VOICE}.onnx.json" ]]; then
  download_atomic "${VOICES_BASE_URL}/ru/ru_RU/dmitri/medium/${RU_VOICE}.onnx.json" "${PIPER_VOICES}/${RU_VOICE}.onnx.json"
fi

chmod -R a+rX "${PIPER_ROOT}"

cat > /usr/local/bin/piper <<EOF
#!/bin/sh
exec ${PIPER_VENV}/bin/piper "\$@"
EOF
chmod 0755 /usr/local/bin/piper

cat > /etc/profile.d/dictator-piper.sh <<EOF
export PIPER_VOICES_DIR="${PIPER_VOICES}"
export PIPER_DEFAULT_VOICE="${PIPER_VOICES}/${EN_VOICE}.onnx"
EOF
chmod 0644 /etc/profile.d/dictator-piper.sh

mkdir -p /etc/systemd/system/dictator-liberated-hermes-agent.service.d
cat > /etc/systemd/system/dictator-liberated-hermes-agent.service.d/piper.conf <<EOF
[Service]
Environment=PIPER_VOICES_DIR=${PIPER_VOICES}
Environment=PIPER_DEFAULT_VOICE=${PIPER_VOICES}/${EN_VOICE}.onnx
EOF
chmod 0644 /etc/systemd/system/dictator-liberated-hermes-agent.service.d/piper.conf
if [[ -d /run/systemd/system ]] && command -v systemctl >/dev/null 2>&1; then
  systemctl daemon-reload || true
fi

command -v ffmpeg >/dev/null
run_smoke_check
mark_installed voice-replies
echo "[voice-replies] Piper TTS installed with EN (${EN_VOICE}) and RU (${RU_VOICE}) neural voices."
