#!/usr/bin/env bash
set -euo pipefail

export DEBIAN_FRONTEND=noninteractive
mkdir -p /opt/dictator-liberated/plugins

mark_installed() {
  date -u +"%Y-%m-%dT%H:%M:%SZ" >"/opt/dictator-liberated/plugins/${1}.installed"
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

wait_for_apt_locks
dpkg --configure -a >/dev/null 2>&1 || true
apt-get -o DPkg::Lock::Timeout=180 update -y
apt-get -o DPkg::Lock::Timeout=180 install -y --no-install-recommends python3-venv python3-numpy sqlite3
python3 - <<'PY'
import sqlite3, json
con = sqlite3.connect(":memory:")
con.execute("CREATE TABLE t (id INTEGER PRIMARY KEY, vec TEXT)")
con.execute("INSERT INTO t VALUES (1, ?)", (json.dumps([0.1, 0.2]),))
assert con.execute("SELECT COUNT(*) FROM t").fetchone()[0] == 1
PY
mark_installed deep-memory
