#!/usr/bin/env bash
set -euo pipefail

export DEBIAN_FRONTEND=noninteractive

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
        print(f"[desktop] Waiting for package lock ({busy})...", flush=True)
        last_log = now
    time.sleep(2)
PY
}

echo "[desktop] Waiting for apt/dpkg locks and repairing any interrupted dpkg state..."
wait_for_apt_locks
dpkg --configure -a >/dev/null 2>&1 || true

echo "[desktop] Updating apt package index..."
apt-get -o DPkg::Lock::Timeout=180 update -y

echo "[desktop] Installing XFCE4 desktop environment, VNC server, and VSOCK bridge..."
apt-get -o DPkg::Lock::Timeout=180 install -y --no-install-recommends \
  xfce4 \
  xfce4-terminal \
  dbus-x11 \
  xvfb \
  x11vnc \
  socat \
  xterm \
  fonts-dejavu-core

install -d -m 0755 /opt/dictator-liberated/bin

cat >/opt/dictator-liberated/bin/run-desktop.sh <<'EOF'
#!/usr/bin/env bash
set -euo pipefail

rm -f /tmp/.X1-lock /tmp/.X11-unix/X1 || true
/usr/bin/Xvfb :1 -screen 0 1440x900x24 -ac +extension GLX +render -noreset &
XVFB_PID=$!
trap 'kill "${XVFB_PID}" 2>/dev/null || true' EXIT

for _ in $(seq 1 50); do
  if [ -S /tmp/.X11-unix/X1 ]; then
    break
  fi
  sleep 0.1
done

exec runuser -u dictator-liberated -- env DISPLAY=:1 HOME=/home/dictator-liberated XDG_RUNTIME_DIR=/tmp/dictator-liberated-runtime \
  dbus-launch --exit-with-session startxfce4
EOF
chmod 0755 /opt/dictator-liberated/bin/run-desktop.sh

cat >/etc/systemd/system/dictator-liberated-desktop.service <<'EOF'
[Unit]
Description=Dictator Virtual Desktop (Xvfb + XFCE4)
After=network.target

[Service]
Type=simple
ExecStartPre=/bin/mkdir -p /tmp/dictator-liberated-runtime
ExecStartPre=/bin/chown dictator-liberated:dictator-liberated /tmp/dictator-liberated-runtime
ExecStartPre=/bin/chmod 0700 /tmp/dictator-liberated-runtime
ExecStart=/opt/dictator-liberated/bin/run-desktop.sh
Restart=on-failure
RestartSec=3

[Install]
WantedBy=multi-user.target
EOF

cat >/etc/systemd/system/dictator-liberated-vnc.service <<'EOF'
[Unit]
Description=Dictator Virtual Desktop VNC Server (x11vnc)
After=dictator-liberated-desktop.service
Requires=dictator-liberated-desktop.service

[Service]
Type=simple
ExecStart=/usr/bin/x11vnc -display :1 -rfbport 5900 -listen 0.0.0.0 -allow 127.0.0.1,10.0.2.2 -forever -shared -nopw -noxdamage
Restart=on-failure
RestartSec=2

[Install]
WantedBy=multi-user.target
EOF

cat >/etc/systemd/system/dictator-liberated-vnc-vsock.service <<'EOF'
[Unit]
Description=Dictator Virtual Desktop VNC VSOCK Bridge (VSOCK 5900 -> 127.0.0.1:5900)
After=dictator-liberated-vnc.service
Requires=dictator-liberated-vnc.service
ConditionPathExists=/dev/vsock

[Service]
Type=simple
ExecStart=/usr/bin/socat VSOCK-LISTEN:5900,reuseaddr,fork TCP:127.0.0.1:5900
Restart=on-failure
RestartSec=2

[Install]
WantedBy=multi-user.target
EOF

if [[ -d /run/systemd/system ]] && command -v systemctl >/dev/null 2>&1; then
  systemctl daemon-reload
  systemctl enable dictator-liberated-desktop.service dictator-liberated-vnc.service dictator-liberated-vnc-vsock.service
  systemctl restart dictator-liberated-desktop.service dictator-liberated-vnc.service dictator-liberated-vnc-vsock.service
fi

command -v startxfce4 >/dev/null
command -v Xvfb >/dev/null
command -v x11vnc >/dev/null
command -v socat >/dev/null

mkdir -p /opt/dictator-liberated/plugins
date -u +"%Y-%m-%dT%H:%M:%SZ" > /opt/dictator-liberated/plugins/desktop.installed

echo "[desktop] XFCE4 virtual desktop and VNC server installed and running."
