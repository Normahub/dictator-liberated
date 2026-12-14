#!/usr/bin/env bash
set -euo pipefail

PKG_NAME="dictator-liberated-desktop"
PKG_VERSION="1.0.0"

echo "[dictator-liberated-rpm] Syncing clean source tree into /build..."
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
export PNPM_STORE_DIR=/cache/pnpm-store

echo "[dictator-liberated-rpm] Installing JS workspace dependencies..."
pnpm install --frozen-lockfile --store-dir "$PNPM_STORE_DIR"

echo "[dictator-liberated-rpm] Building workspace JS packages..."
pnpm --filter @dictator-liberated/design-tokens build
pnpm --filter @dictator-liberated/i18n build

echo "[dictator-liberated-rpm] Building @dictator-liberated/desktop release binary..."
if [[ -n "${DICTATOR_LIBERATED_TG_API_ID:-}" && -n "${DICTATOR_LIBERATED_TG_API_HASH:-}" ]]; then
  echo "[dictator-liberated-rpm] Telegram MTProto build credentials: EMBEDDED (api_id len=${#DICTATOR_LIBERATED_TG_API_ID}, api_hash len=${#DICTATOR_LIBERATED_TG_API_HASH})"
else
  echo "[dictator-liberated-rpm] WARNING: Telegram MTProto build credentials NOT set!" >&2
fi
pnpm --filter @dictator-liberated/desktop tauri build --no-bundle

BIN_PATH="${CARGO_TARGET_DIR}/release/dictator-liberated-desktop"
if [[ ! -x "$BIN_PATH" ]]; then
  echo "[dictator-liberated-rpm] ERROR: Expected binary not found at ${BIN_PATH}" >&2
  exit 1
fi

echo "[dictator-liberated-rpm] Staging RPM build tree..."
RPMBUILD_ROOT="${HOME}/rpmbuild"
mkdir -p "${RPMBUILD_ROOT}"/{BUILD,BUILDROOT,RPMS,SOURCES,SPECS,SRPMS}

STAGE_DIR="/tmp/rpm-stage/${PKG_NAME}-${PKG_VERSION}"
rm -rf /tmp/rpm-stage
mkdir -p "${STAGE_DIR}/icons"

cp -f "$BIN_PATH" "${STAGE_DIR}/dictator-liberated-desktop"
cp -f /build/packaging/rpm/dictator-liberated-desktop.desktop "${STAGE_DIR}/dictator-liberated-desktop.desktop"
cp -f /build/packaging/linux/dictator-liberated-vsock.conf "${STAGE_DIR}/dictator-liberated-vsock.conf"
cp -f /build/packaging/linux/99-dictator-liberated-vsock.rules "${STAGE_DIR}/99-dictator-liberated-vsock.rules"
cp -f /build/apps/desktop/src-tauri/icons/32x32.png "${STAGE_DIR}/icons/32x32.png"
cp -f /build/apps/desktop/src-tauri/icons/128x128.png "${STAGE_DIR}/icons/128x128.png"
cp -f /build/apps/desktop/src-tauri/icons/128x128@2x.png "${STAGE_DIR}/icons/128x128@2x.png"
cp -f /build/apps/desktop/src-tauri/icons/icon.png "${STAGE_DIR}/icons/icon.png"

tar -C /tmp/rpm-stage -czf "${RPMBUILD_ROOT}/SOURCES/${PKG_NAME}-${PKG_VERSION}.tar.gz" "${PKG_NAME}-${PKG_VERSION}"
rm -rf /tmp/rpm-stage

cp -f /build/packaging/rpm/dictator-liberated.spec "${RPMBUILD_ROOT}/SPECS/dictator-liberated.spec"

echo "[dictator-liberated-rpm] Running rpmbuild -bb..."
rpmbuild --define "_topdir ${RPMBUILD_ROOT}" -bb "${RPMBUILD_ROOT}/SPECS/dictator-liberated.spec"

shopt -s nullglob
RPMS=("${RPMBUILD_ROOT}"/RPMS/*/*.rpm)
if [[ ${#RPMS[@]} -eq 0 ]]; then
  echo "[dictator-liberated-rpm] ERROR: No .rpm artifact found in ${RPMBUILD_ROOT}/RPMS/" >&2
  exit 1
fi

for rpm_pkg in "${RPMS[@]}"; do
  base="$(basename "$rpm_pkg")"
  dest="/out/${base}"
  cp -f "$rpm_pkg" "$dest"
  (
    cd /out
    sha256sum "$base" > "${base}.sha256"
  )
  echo ""
  echo "=== rpm -qip ${base} ==="
  rpm -qip "$dest"
  echo ""
  echo "=== rpm -qlp ${base} ==="
  rpm -qlp "$dest"
  echo ""
  echo "=== rpm -qpR ${base} ==="
  rpm -qpR "$dest"
  if [[ -n "${HOST_UID:-}" && -n "${HOST_GID:-}" && "${HOST_UID}" != "0" ]]; then
    chown "${HOST_UID}:${HOST_GID}" "$dest" "${dest}.sha256" || true
  fi
done

echo "[dictator-liberated-rpm] Done."
