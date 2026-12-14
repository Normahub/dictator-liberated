#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"

UBUNTU_VERSION="22.04"
RUNTIME=""
OUT_DIR="${REPO_ROOT}/dist/deb"
NO_CACHE=""
REQUIRE_TG_CREDS="${DICTATOR_LIBERATED_REQUIRE_TG_CREDS:-0}"
DICTATOR_DEB_REVISION="${DICTATOR_DEB_REVISION:-$(git -C "$REPO_ROOT" rev-list --count HEAD 2>/dev/null || echo 2)}"

usage() {
  cat <<'EOF'
Usage: scripts/build-ubuntu-deb.sh [options]

Builds a self-contained Ubuntu .deb package for Dictator inside a clean Ubuntu container
(default Ubuntu 22.04 baseline -> runs on Ubuntu 22.04, 24.04, 24.10, 25.04+).

Options:
  --ubuntu <22.04|24.04>   Ubuntu base image version (default: 22.04)
  --runtime <docker|podman> Container runtime override (default: auto-detect)
  --out <dir>              Output directory for .deb and .sha256 (default: dist/deb)
  --no-cache               Rebuild builder image without layer cache
  --require-tg-creds       Fail if DICTATOR_LIBERATED_TG_API_ID / DICTATOR_LIBERATED_TG_API_HASH are missing
  -h, --help               Show this help
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --ubuntu)
      UBUNTU_VERSION="${2:?missing value for --ubuntu}"
      shift 2
      ;;
    --runtime)
      RUNTIME="${2:?missing value for --runtime}"
      shift 2
      ;;
    --out)
      OUT_DIR="${2:?missing value for --out}"
      shift 2
      ;;
    --no-cache)
      NO_CACHE="--no-cache"
      shift
      ;;
    --require-tg-creds)
      REQUIRE_TG_CREDS="1"
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

if [[ -n "$RUNTIME" ]]; then
  case "$RUNTIME" in
    docker|podman) ;;
    *)
      echo "ERROR: Unsupported --runtime '$RUNTIME' (expected 'docker' or 'podman')." >&2
      exit 2
      ;;
  esac
else
  if command -v docker >/dev/null 2>&1 && docker info >/dev/null 2>&1; then
    RUNTIME="docker"
  elif command -v podman >/dev/null 2>&1 && podman info >/dev/null 2>&1; then
    RUNTIME="podman"
  else
    echo "ERROR: Neither docker nor podman is running/accessible." >&2
    echo "Start Docker (e.g. 'sudo systemctl start docker') or configure rootless Podman, then re-run:" >&2
    echo "  bash scripts/build-ubuntu-deb.sh" >&2
    exit 1
  fi
fi

mkdir -p "$OUT_DIR"
OUT_DIR="$(cd "$OUT_DIR" && pwd)"

IMAGE_TAG="dictator-liberated-ubuntu-deb-builder:${UBUNTU_VERSION}"
echo "[dictator-liberated-deb] Runtime: ${RUNTIME} | Base: ubuntu:${UBUNTU_VERSION} | Rev: ${DICTATOR_DEB_REVISION} | Out: ${OUT_DIR}"

BUILD_ARGS=(
  build
  -f "${REPO_ROOT}/packaging/ubuntu/Dockerfile"
  --build-arg "UBUNTU_VERSION=${UBUNTU_VERSION}"
  -t "${IMAGE_TAG}"
)
if [[ -n "$NO_CACHE" ]]; then
  BUILD_ARGS+=("$NO_CACHE")
fi
BUILD_ARGS+=("${REPO_ROOT}/packaging/ubuntu")

"$RUNTIME" "${BUILD_ARGS[@]}"

TG_ENV_FILE="$(mktemp)"
chmod 600 "$TG_ENV_FILE"
cleanup_tg_env() {
  rm -f "${TG_ENV_FILE:-}"
}
trap cleanup_tg_env EXIT INT TERM

TG_CREDS_STATUS="$(python3 - "$TG_ENV_FILE" <<'PYEOF'
import os, pathlib, re, sys

out_path = pathlib.Path(sys.argv[1])
api_id = os.environ.get("DICTATOR_LIBERATED_TG_API_ID", "").strip()
api_hash = os.environ.get("DICTATOR_LIBERATED_TG_API_HASH", "").strip()

def read_cargo_env(cfg_path: pathlib.Path):
    if not cfg_path.is_file():
        return "", ""
    raw = cfg_path.read_text(encoding="utf-8", errors="ignore")
    try:
        import tomllib
        parsed = tomllib.loads(raw)
        env_tbl = parsed.get("env")
        if isinstance(env_tbl, dict):
            def _extract(k):
                v = env_tbl.get(k)
                if isinstance(v, str):
                    return v.strip()
                if isinstance(v, dict):
                    val = v.get("value")
                    if isinstance(val, str):
                        return val.strip()
                    if isinstance(val, int):
                        return str(val)
                if isinstance(v, int):
                    return str(v)
                return ""
            return _extract("DICTATOR_LIBERATED_TG_API_ID"), _extract("DICTATOR_LIBERATED_TG_API_HASH")
    except Exception:
        pass
    found_id, found_hash = "", ""
    m_id = re.search(r'(?m)^\s*DICTATOR_LIBERATED_TG_API_ID\s*=\s*(?:"([^"]+)"|\'([^\']+)\'|\{\s*value\s*=\s*"([^"]+)"|(\d+))', raw)
    if m_id:
        found_id = next((g for g in m_id.groups() if g), "").strip()
    m_hash = re.search(r'(?m)^\s*DICTATOR_LIBERATED_TG_API_HASH\s*=\s*(?:"([^"]+)"|\'([^\']+)\'|\{\s*value\s*=\s*"([^"]+)")', raw)
    if m_hash:
        found_hash = next((g for g in m_hash.groups() if g), "").strip()
    return found_id, found_hash

if not (api_id and api_hash):
    home = pathlib.Path.home()
    for candidate in (home / ".cargo" / "config.toml", home / ".cargo" / "config"):
        cid, chash = read_cargo_env(candidate)
        if not api_id and cid:
            api_id = cid
        if not api_hash and chash:
            api_hash = chash
        if api_id and api_hash:
            break

if api_id and api_hash:
    out_path.write_text(f"DICTATOR_LIBERATED_TG_API_ID={api_id}\nDICTATOR_LIBERATED_TG_API_HASH={api_hash}\n", encoding="utf-8")
    print("EMBEDDED")
else:
    print("MISSING")
PYEOF
)"

echo "[dictator-liberated-deb] Host Telegram MTProto credentials: ${TG_CREDS_STATUS}"
if [[ "$REQUIRE_TG_CREDS" == "1" && "$TG_CREDS_STATUS" != "EMBEDDED" ]]; then
  echo "ERROR: DICTATOR_LIBERATED_TG_API_ID / DICTATOR_LIBERATED_TG_API_HASH not found in environment or ~/.cargo/config.toml" >&2
  exit 1
fi

RUN_ARGS=(
  run --rm
  -v "${REPO_ROOT}:/src:ro"
  -v "${OUT_DIR}:/out"
  -v "dictator-liberated-deb-cargo-registry:/usr/local/cargo/registry"
  -v "dictator-liberated-deb-cargo-git:/usr/local/cargo/git"
  -v "dictator-liberated-deb-target-${UBUNTU_VERSION}:/cache/target"
  -v "dictator-liberated-deb-pnpm-store:/cache/pnpm-store"
  -e "CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-2}"
  -e "DICTATOR_BUILD_NUMBER=${DICTATOR_DEB_REVISION}"
)

if [[ "$TG_CREDS_STATUS" == "EMBEDDED" ]]; then
  RUN_ARGS+=(--env-file "$TG_ENV_FILE")
fi

if [[ "$RUNTIME" == "docker" ]]; then
  RUN_ARGS+=(-e "HOST_UID=$(id -u)" -e "HOST_GID=$(id -g)")
fi

RUN_ARGS+=("${IMAGE_TAG}")

"$RUNTIME" "${RUN_ARGS[@]}"

POSTPROCESS_SCRIPT="$(cat <<'PPEOF'
set -euo pipefail
TARGET_DIR="${1:?missing target dir}"
DEB_REV="${2:?missing deb revision}"
shopt -s nullglob
DEBS=("${TARGET_DIR}"/*.deb)
if [[ ${#DEBS[@]} -eq 0 ]]; then
  echo "[dictator-liberated-deb] ERROR: No .deb artifact found in ${TARGET_DIR} for post-processing." >&2
  exit 1
fi

for deb in "${DEBS[@]}"; do
  base="$(basename "$deb")"
  work_dir="$(mktemp -d)"
  trap 'rm -rf "${work_dir:-}"' EXIT

  echo "[dictator-liberated-deb] Post-processing ${base} (rev=${DEB_REV})..."
  dpkg-deb -R "$deb" "$work_dir"

  # 1. Remove duplicate Tauri-generated Dictator.desktop inside archive
  rm -f "${work_dir}/usr/share/applications/Dictator.desktop"

  # 2. Strip shipped desktop ELF binary
  bin_file="${work_dir}/usr/bin/dictator-liberated-desktop"
  if [[ -f "$bin_file" ]] && command -v strip >/dev/null 2>&1; then
    strip --strip-unneeded "$bin_file" 2>/dev/null || strip "$bin_file" 2>/dev/null || true
  fi

  # 3. Deduplicate Depends: and set Version: <ver>-<rev> in DEBIAN/control
  control_file="${work_dir}/DEBIAN/control"
  if [[ -f "$control_file" ]]; then
    awk -v rev="$DEB_REV" '
      function trim(s) {
        gsub(/^[ \t]+|[ \t]+$/, "", s)
        return s
      }
      /^Version:[ \t]*/ {
        val = $0
        sub(/^Version:[ \t]*/, "", val)
        val = trim(val)
        sub(/-[^-]*$/, "", val)
        print "Version: " val "-" rev
        next
      }
      /^Depends:[ \t]*/ {
        val = $0
        sub(/^Depends:[ \t]*/, "", val)
        n = split(val, parts, ",")
        delete seen
        out = ""
        for (i = 1; i <= n; i++) {
          item = trim(parts[i])
          if (item != "" && !(item in seen)) {
            seen[item] = 1
            out = (out == "" ? item : out ", " item)
          }
        }
        print "Depends: " out
        next
      }
      { print }
    ' "$control_file" > "${control_file}.tmp"
    mv -f "${control_file}.tmp" "$control_file"
  fi

  # 4. Regenerate DEBIAN/md5sums if present so dpkg --verify passes cleanly
  if [[ -f "${work_dir}/DEBIAN/md5sums" ]]; then
    (
      cd "$work_dir"
      find . -type f ! -path './DEBIAN/*' -printf '%P\0' \
        | LC_ALL=C sort -z \
        | xargs -0 -r md5sum > DEBIAN/md5sums
    )
  fi

  # 5. Repack with root-owner-group and regenerate .sha256 from FINAL .deb
  repacked="${deb}.repacked"
  dpkg-deb --root-owner-group -b "$work_dir" "$repacked"
  mv -f "$repacked" "$deb"
  (
    cd "$TARGET_DIR"
    sha256sum "$base" > "${base}.sha256"
  )

  if [[ -n "${HOST_UID:-}" && -n "${HOST_GID:-}" && "${HOST_UID}" != "0" ]]; then
    chown "${HOST_UID}:${HOST_GID}" "$deb" "${deb}.sha256" || true
  fi

  rm -rf "$work_dir"
  trap - EXIT
done
PPEOF
)"

if command -v dpkg-deb >/dev/null 2>&1 && command -v strip >/dev/null 2>&1; then
  bash -c "$POSTPROCESS_SCRIPT" -- "$OUT_DIR" "$DICTATOR_DEB_REVISION"
else
  PP_RUN_ARGS=(
    run --rm
    --entrypoint /bin/bash
    -v "${OUT_DIR}:/out"
  )
  if [[ "$RUNTIME" == "docker" ]]; then
    PP_RUN_ARGS+=(-e "HOST_UID=$(id -u)" -e "HOST_GID=$(id -g)")
  fi
  PP_RUN_ARGS+=("${IMAGE_TAG}" -c "$POSTPROCESS_SCRIPT" -- /out "$DICTATOR_DEB_REVISION")
  "$RUNTIME" "${PP_RUN_ARGS[@]}"
fi

echo ""
echo "========================================================================"
echo " Ubuntu .deb package(s) ready in: ${OUT_DIR}"
ls -lh "${OUT_DIR}"/*.deb "${OUT_DIR}"/*.deb.sha256 2>/dev/null || true
FIRST_DEB="$(ls -1t "${OUT_DIR}"/*.deb 2>/dev/null | head -n 1 || true)"
if [[ -n "$FIRST_DEB" ]]; then
  DEB_NAME="$(basename "$FIRST_DEB")"
  echo ""
  echo " Send '${DEB_NAME}' to the Ubuntu tester. Install command:"
  echo "   sudo apt update && sudo apt install ./${DEB_NAME}"
fi
echo "========================================================================"
