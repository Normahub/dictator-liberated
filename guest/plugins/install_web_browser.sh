#!/usr/bin/env bash
# Dictator guest Web Browser (Playwright + headless Chromium) installer.
set -euo pipefail

export DEBIAN_FRONTEND=noninteractive
mkdir -p /opt/dictator-liberated/plugins

PW_ROOT="/opt/dictator-liberated/playwright"
PW_VENV="${PW_ROOT}/venv"
PW_BROWSERS="${PW_ROOT}/browsers"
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
  local smoke_code='from playwright.sync_api import sync_playwright
with sync_playwright() as p:
    b = p.chromium.launch(headless=True)
    page = b.new_page()
    page.set_content("<h1>ok</h1>")
    assert page.locator("h1").text_content() == "ok"
    b.close()'
  if id -u dictator-liberated >/dev/null 2>&1; then
    runuser -u dictator-liberated -- env PLAYWRIGHT_BROWSERS_PATH="${PW_BROWSERS}" "${PW_VENV}/bin/python" -c "${smoke_code}" </dev/null
  else
    PLAYWRIGHT_BROWSERS_PATH="${PW_BROWSERS}" "${PW_VENV}/bin/python" -c "${smoke_code}" </dev/null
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

if [[ "$FORCE_REINSTALL" -eq 0 ]] \
  && [[ -x "${PW_VENV}/bin/playwright" ]] \
  && [[ -d "${PW_BROWSERS}" ]] \
  && run_smoke_check >/dev/null 2>&1; then
  echo "[web-browser] Playwright + Chromium is already installed at ${PW_ROOT}."
  mark_installed web-browser
  exit 0
fi

wait_for_apt_locks
dpkg --configure -a >/dev/null 2>&1 || true
apt-get -o DPkg::Lock::Timeout=180 update -y

# Base Python venv + Debian 13 (Trixie) / Debian 12 Chromium shared-library dependencies.
apt-get -o DPkg::Lock::Timeout=180 install -y --no-install-recommends \
  python3-venv ca-certificates curl \
  libnss3 libnspr4 libdrm2 libxkbcommon0 libxcomposite1 libxdamage1 \
  libxfixes3 libxrandr2 libgbm1 libpango-1.0-0 libcairo2 libxshmfence1 \
  fonts-liberation fonts-noto-color-emoji

# Debian 13 (t64 transition) vs Debian 12 ABI package names.
for pkg_pair in \
  "libatk1.0-0t64|libatk1.0-0" \
  "libatk-bridge2.0-0t64|libatk-bridge2.0-0" \
  "libcups2t64|libcups2" \
  "libasound2t64|libasound2" \
  "libatspi2.0-0t64|libatspi2.0-0"
do
  IFS='|' read -r primary fallback <<<"$pkg_pair"
  apt-get -o DPkg::Lock::Timeout=180 install -y --no-install-recommends "$primary" \
    || apt-get -o DPkg::Lock::Timeout=180 install -y --no-install-recommends "$fallback"
done

mkdir -p "${PW_ROOT}" "${PW_BROWSERS}"
if [[ ! -x "${PW_VENV}/bin/python" ]]; then
  python3 -m venv "${PW_VENV}"
fi

"${PW_VENV}/bin/pip" install --no-cache-dir --upgrade pip
"${PW_VENV}/bin/pip" install --no-cache-dir playwright

export PLAYWRIGHT_BROWSERS_PATH="${PW_BROWSERS}"
"${PW_VENV}/bin/playwright" install-deps chromium >/dev/null 2>&1 || true
"${PW_VENV}/bin/playwright" install chromium

chmod -R a+rX "${PW_ROOT}"
cat > /usr/local/bin/playwright <<EOF
#!/bin/sh
exec ${PW_VENV}/bin/playwright "\$@"
EOF
chmod 0755 /usr/local/bin/playwright

cat > /usr/local/bin/playwright-python <<EOF
#!/bin/sh
exec ${PW_VENV}/bin/python "\$@"
EOF
chmod 0755 /usr/local/bin/playwright-python

cat > /etc/profile.d/dictator-playwright.sh <<EOF
export PLAYWRIGHT_BROWSERS_PATH="${PW_BROWSERS}"
EOF
chmod 0644 /etc/profile.d/dictator-playwright.sh

mkdir -p /etc/systemd/system/dictator-liberated-hermes-agent.service.d
cat > /etc/systemd/system/dictator-liberated-hermes-agent.service.d/playwright.conf <<EOF
[Service]
Environment=PLAYWRIGHT_BROWSERS_PATH=${PW_BROWSERS}
EOF
chmod 0644 /etc/systemd/system/dictator-liberated-hermes-agent.service.d/playwright.conf
if [[ -d /run/systemd/system ]] && command -v systemctl >/dev/null 2>&1; then
  systemctl daemon-reload || true
fi

run_smoke_check
mark_installed web-browser
echo "[web-browser] Playwright + headless Chromium installed and verified."
