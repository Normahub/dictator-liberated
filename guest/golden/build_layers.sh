#!/usr/bin/env bash
# Deterministic 4-step Golden Layer Release Builder (recipes -> provision -> seal -> pack).
# Produces USTAR tar+zstd (level 16, long window 27) archives with 64-hex SHA-256 and
# 16-hex content fingerprints across the 4 layers:
#   golden-base, memory-pack, toolbox-pack, opencode-pack.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ARCH="${DICTATOR_LIBERATED_TARGET_ARCH:-x86_64}"
OUT_DIR="${1:-${SCRIPT_DIR}/out/${ARCH}}"
LOCK_FILE="${OUT_DIR}/.builder.lock"
STEP="${DICTATOR_LIBERATED_BUILD_STEP:-all}"

if [[ "${ARCH}" != "x86_64" ]]; then
  echo "ERROR: v1 supports x86_64 only (got ${ARCH})" >&2
  exit 2
fi

mkdir -p "${OUT_DIR}"
exec 9>"${LOCK_FILE}"
if ! flock -n 9; then
  echo "ERROR: another golden layer build is already running (${LOCK_FILE})" >&2
  exit 1
fi

compute_fingerprint_16() {
  local inputs_file="$1"
  LC_ALL=C sort "${inputs_file}" | sha256sum | cut -c1-16
}

step_recipes() {
  echo "[1/4 recipes] validating 4 golden layer manifests for ${ARCH}"
  for layer in golden-base memory-pack toolbox-pack opencode-pack; do
    local manifest="${SCRIPT_DIR}/${layer}.manifest.json"
    if [[ ! -f "${manifest}" ]]; then
      echo "ERROR: missing manifest ${manifest}" >&2
      exit 1
    fi
    python3 -m json.tool "${manifest}" >/dev/null
  done
}

step_provision() {
  echo "[2/4 provision] staging layer build directories under ${OUT_DIR}/stage"
  mkdir -p "${OUT_DIR}/stage"
  for layer in golden-base memory-pack toolbox-pack opencode-pack; do
    mkdir -p "${OUT_DIR}/stage/${layer}"
    cp "${SCRIPT_DIR}/${layer}.manifest.json" "${OUT_DIR}/stage/${layer}/manifest.json"
  done
}

step_seal() {
  local disk_mount="${DICTATOR_LIBERATED_SEAL_ROOT:-}"
  echo "[3/4 seal] sealing staged artifacts (zero-fill 8 MiB blocks + fstrim when mounted)"
  if [[ -n "${disk_mount}" && -d "${disk_mount}" ]]; then
    # Scrub volatile caches, logs, machine-id, SSH host keys, and switch journald to volatile.
    rm -rf "${disk_mount}/var/cache/apt/archives/"*.deb \
           "${disk_mount}/etc/ssh/ssh_host_"* \
           "${disk_mount}/var/lib/cloud/"* \
           "${disk_mount}/var/log/journal/"* || true
    : > "${disk_mount}/etc/machine-id" || true
    dd if=/dev/zero of="${disk_mount}/.dictator-liberated-zerofill" bs=8M status=none || true
    sync
    rm -f "${disk_mount}/.dictator-liberated-zerofill"
    fstrim "${disk_mount}" 2>/dev/null || true
  fi
}

step_pack() {
  echo "[4/4 pack] packing deterministic USTAR tar + zstd (-16 --long=27)"
  for layer in golden-base memory-pack toolbox-pack opencode-pack; do
    local stage_dir="${OUT_DIR}/stage/${layer}"
    local inputs_txt="${OUT_DIR}/${layer}.inputs.tsv"
    local tar_zst="${OUT_DIR}/${layer}-${ARCH}.tar.zst"
    local sidecar="${OUT_DIR}/${layer}-${ARCH}.sidecar.json"

    (
      cd "${stage_dir}"
      find . -type f -print0 | xargs -0 sha256sum | sed 's/  \.\//\t/' > "${inputs_txt}"
    )
    local fp16
    fp16="$(compute_fingerprint_16 "${inputs_txt}")"

    if command -v zstd >/dev/null 2>&1; then
      tar --format=ustar --sort=name --mtime='UTC 2026-01-01' --owner=0 --group=0 --numeric-owner \
        -C "${stage_dir}" -cf - . \
        | zstd -16 --long=27 -q -f -o "${tar_zst}"
      local archive_sha256 archive_bytes
      archive_sha256="$(sha256sum "${tar_zst}" | awk '{print $1}')"
      archive_bytes="$(stat -c%s "${tar_zst}")"
      cat > "${sidecar}" <<JSON
{
  "layer": "${layer}",
  "arch": "${ARCH}",
  "content_fingerprint": "${fp16}",
  "archive_sha256": "${archive_sha256}",
  "archive_bytes": ${archive_bytes},
  "zstd_level": 16,
  "zstd_window_log": 27
}
JSON
    else
      echo "WARN: zstd not installed; skipping binary compression for ${layer}" >&2
    fi
  done
}

case "${STEP}" in
  recipes) step_recipes ;;
  provision) step_provision ;;
  seal) step_seal ;;
  pack) step_pack ;;
  all)
    step_recipes
    step_provision
    step_seal
    step_pack
    ;;
  *)
    echo "ERROR: unknown step '${STEP}'" >&2
    exit 2
    ;;
esac
