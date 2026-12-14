#!/usr/bin/env bash
set -euo pipefail

echo "[dictator-liberated-deb] Syncing clean source tree into /build..."
mkdir -p /build /cache/target /cache/pnpm-store /out
rsync -a --delete \
  --exclude '.git' \
  --exclude 'target' \
  --exclude 'node_modules' \
  --exclude 'dist' \
  --exclude 'apps/desktop/dist' \
  --exclude 'packages/*/dist' \
  /src/ /build/

cd /build

export CARGO_TARGET_DIR=/cache/target
export CARGO_TERM_PROGRESS_WHEN=never
export PNPM_STORE_DIR=/cache/pnpm-store

echo "[dictator-liberated-deb] Installing JS workspace dependencies..."
pnpm install --frozen-lockfile --store-dir "$PNPM_STORE_DIR"

echo "[dictator-liberated-deb] Building @dictator-liberated/desktop Debian package..."
if [[ -n "${DICTATOR_LIBERATED_TG_API_ID:-}" && -n "${DICTATOR_LIBERATED_TG_API_HASH:-}" ]]; then
  echo "[dictator-liberated-deb] Telegram MTProto build credentials: EMBEDDED (api_id len=${#DICTATOR_LIBERATED_TG_API_ID}, api_hash len=${#DICTATOR_LIBERATED_TG_API_HASH})"
else
  echo "[dictator-liberated-deb] WARNING: Telegram MTProto build credentials NOT set!" >&2
fi
rm -f "${CARGO_TARGET_DIR}"/release/bundle/deb/*.deb
pnpm --filter @dictator-liberated/desktop tauri build --bundles deb

BIN_PATH="${CARGO_TARGET_DIR}/release/dictator-liberated-desktop"
if [[ -f "$BIN_PATH" ]]; then
  echo "[dictator-liberated-deb] Checking GLIBC symbol ceiling on dictator-liberated-desktop:"
  objdump -T "$BIN_PATH" | grep -oE 'GLIBC_[0-9]+\.[0-9]+' | sort -Vu | tail -n 5 || true
fi

shopt -s nullglob
DEBS=("${CARGO_TARGET_DIR}"/release/bundle/deb/*.deb)
if [[ ${#DEBS[@]} -eq 0 ]]; then
  echo "[dictator-liberated-deb] ERROR: No .deb artifact found in ${CARGO_TARGET_DIR}/release/bundle/deb/" >&2
  exit 1
fi

for deb in "${DEBS[@]}"; do
  base="$(basename "$deb")"
  dest="/out/${base}"
  cp -f "$deb" "$dest"
  (
    cd /out
    sha256sum "$base" > "${base}.sha256"
  )
  echo ""
  echo "=== dpkg-deb -I ${base} ==="
  dpkg-deb -I "$dest"
  echo ""
  echo "=== Key packaged files ==="
  dpkg-deb -c "$dest" | grep -E 'dictator-liberated-desktop|dictator-liberated-vsock|\.desktop|icons' || true
  if [[ -n "${HOST_UID:-}" && -n "${HOST_GID:-}" && "${HOST_UID}" != "0" ]]; then
    chown "${HOST_UID}:${HOST_GID}" "$dest" "${dest}.sha256" || true
  fi
done

echo "[dictator-liberated-deb] Done."
