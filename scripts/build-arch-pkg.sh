#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"

RUNTIME=""
OUT_DIR="${REPO_ROOT}/dist/arch"
NO_CACHE=""
REQUIRE_TG_CREDS="${DICTATOR_LIBERATED_REQUIRE_TG_CREDS:-0}"

usage() {
  cat <<'EOF'
Usage: scripts/build-arch-pkg.sh [options]

Builds an Arch Linux .pkg.tar.zst package for Dictator inside a clean Arch Linux container.

Options:
  --runtime <docker|podman> Container runtime override (default: auto-detect)
  --out <dir>               Output directory for .pkg.tar.zst and .sha256 (default: dist/arch)
  --no-cache                Rebuild builder image without layer cache
  --require-tg-creds        Fail if DICTATOR_LIBERATED_TG_API_ID / DICTATOR_LIBERATED_TG_API_HASH are missing
  -h, --help                Show this help
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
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

if [[ -z "$RUNTIME" ]]; then
  if command -v docker >/dev/null 2>&1 && docker info >/dev/null 2>&1; then
    RUNTIME="docker"
  elif command -v podman >/dev/null 2>&1 && podman info >/dev/null 2>&1; then
    RUNTIME="podman"
  else
    echo "ERROR: Neither docker nor podman is running/accessible." >&2
    echo "Start Docker (e.g. 'sudo systemctl start docker') or configure rootless Podman, then re-run:" >&2
    echo "  bash scripts/build-arch-pkg.sh" >&2
    exit 1
  fi
fi

mkdir -p "$OUT_DIR"
OUT_DIR="$(cd "$OUT_DIR" && pwd)"

IMAGE_TAG="dictator-liberated-arch-pkg-builder:latest"
echo "[dictator-liberated-arch] Runtime: ${RUNTIME} | Base: archlinux:latest | Out: ${OUT_DIR}"

BUILD_ARGS=(
  build
  -f "${REPO_ROOT}/packaging/arch/Dockerfile"
  -t "${IMAGE_TAG}"
)
if [[ -n "$NO_CACHE" ]]; then
  BUILD_ARGS+=("$NO_CACHE")
fi
BUILD_ARGS+=("${REPO_ROOT}/packaging/arch")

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
                if isinstance(v, dict) and isinstance(v.get("value"), str):
                    return v["value"].strip()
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

echo "[dictator-liberated-arch] Host Telegram MTProto credentials: ${TG_CREDS_STATUS}"
if [[ "$REQUIRE_TG_CREDS" == "1" && "$TG_CREDS_STATUS" != "EMBEDDED" ]]; then
  echo "ERROR: DICTATOR_LIBERATED_TG_API_ID / DICTATOR_LIBERATED_TG_API_HASH not found in environment or ~/.cargo/config.toml" >&2
  exit 1
fi

RUN_ARGS=(
  run --rm
  -v "${REPO_ROOT}:/src:ro"
  -v "${OUT_DIR}:/out"
  -v "dictator-liberated-arch-cargo-registry:/usr/local/cargo/registry"
  -v "dictator-liberated-arch-cargo-git:/usr/local/cargo/git"
  -v "dictator-liberated-arch-target:/cache/target"
  -v "dictator-liberated-arch-pnpm-store:/cache/pnpm-store"
  -e "CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-2}"
)

if [[ "$TG_CREDS_STATUS" == "EMBEDDED" ]]; then
  RUN_ARGS+=(--env-file "$TG_ENV_FILE")
fi

if [[ "$RUNTIME" == "docker" ]]; then
  RUN_ARGS+=(-e "HOST_UID=$(id -u)" -e "HOST_GID=$(id -g)")
fi

RUN_ARGS+=("${IMAGE_TAG}")

"$RUNTIME" "${RUN_ARGS[@]}"

echo ""
echo "========================================================================"
echo " Arch Linux .pkg.tar.zst package(s) ready in: ${OUT_DIR}"
ls -lh "${OUT_DIR}"/*.pkg.tar.zst "${OUT_DIR}"/*.pkg.tar.zst.sha256 2>/dev/null || true
FIRST_PKG="$(ls -1t "${OUT_DIR}"/*.pkg.tar.zst 2>/dev/null | head -n 1 || true)"
if [[ -n "$FIRST_PKG" ]]; then
  PKG_NAME="$(basename "$FIRST_PKG")"
  echo ""
  echo " Install command on Arch Linux:"
  echo "   sudo pacman -U ./${PKG_NAME}"
fi
echo "========================================================================"
