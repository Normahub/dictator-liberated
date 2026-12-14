#!/usr/bin/env bash
set -euo pipefail

echo "[dictator-liberated-arch] Syncing clean source tree into /build/src-tree..."
mkdir -p /build/src-tree /build/pkg /build/pkg/out /cache/target /cache/pnpm-store /out \
  /usr/local/cargo/registry /usr/local/cargo/git

rsync -a --delete \
  --exclude '.git' \
  --exclude 'target' \
  --exclude 'node_modules' \
  --exclude 'dist' \
  --exclude 'apps/desktop/dist' \
  --exclude 'packages/*/dist' \
  /src/ /build/src-tree/

cp -f /build/src-tree/packaging/arch/PKGBUILD /build/pkg/PKGBUILD
cp -f /build/src-tree/packaging/arch/dictator-liberated-desktop.install /build/pkg/dictator-liberated-desktop.install

chown -R builder:builder \
  /build \
  /cache/target \
  /cache/pnpm-store \
  /usr/local/cargo/registry \
  /usr/local/cargo/git

export DICTATOR_LIBERATED_SRC_DIR=/build/src-tree
export CARGO_TARGET_DIR=/cache/target
export PNPM_STORE_DIR=/cache/pnpm-store
export PKGEXT='.pkg.tar.zst'
export PKGDEST=/build/pkg/out

if [[ -n "${DICTATOR_LIBERATED_TG_API_ID:-}" && -n "${DICTATOR_LIBERATED_TG_API_HASH:-}" ]]; then
  echo "[dictator-liberated-arch] Telegram MTProto build credentials: EMBEDDED (api_id len=${#DICTATOR_LIBERATED_TG_API_ID}, api_hash len=${#DICTATOR_LIBERATED_TG_API_HASH})"
else
  echo "[dictator-liberated-arch] WARNING: Telegram MTProto build credentials NOT set!" >&2
fi

echo "[dictator-liberated-arch] Running makepkg as builder..."
su -p -s /bin/bash builder -c 'export HOME=/home/builder; cd /build/pkg && exec makepkg -f --noconfirm'

BIN_PATH="${CARGO_TARGET_DIR}/release/dictator-liberated-desktop"
if [[ -f "$BIN_PATH" ]]; then
  echo "[dictator-liberated-arch] Checking GLIBC symbol ceiling on dictator-liberated-desktop:"
  objdump -T "$BIN_PATH" | grep -oE 'GLIBC_[0-9]+\.[0-9]+' | sort -Vu | tail -n 5 || true
fi

shopt -s nullglob
PKGS=("${PKGDEST}"/*.pkg.tar.zst)
if [[ ${#PKGS[@]} -eq 0 ]]; then
  echo "[dictator-liberated-arch] ERROR: No .pkg.tar.zst artifact found in ${PKGDEST}" >&2
  exit 1
fi

for pkg in "${PKGS[@]}"; do
  base="$(basename "$pkg")"
  dest="/out/${base}"
  cp -f "$pkg" "$dest"
  (
    cd /out
    sha256sum "$base" > "${base}.sha256"
  )
  echo ""
  echo "=== pacman -Qip ${base} ==="
  pacman -Qip "$dest" || true
  echo ""
  echo "=== Key packaged files ==="
  pacman -Qlp "$dest" | grep -E 'dictator-liberated-desktop|dictator-liberated-vsock|\.desktop|icons' || true
  if [[ -n "${HOST_UID:-}" && -n "${HOST_GID:-}" && "${HOST_UID}" != "0" ]]; then
    chown "${HOST_UID}:${HOST_GID}" "$dest" "${dest}.sha256" || true
  fi
done

echo "[dictator-liberated-arch] Done."
