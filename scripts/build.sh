#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

# Ensure standard user toolchain directories (rustup/cargo, pnpm, mise, nvm) are in PATH
prepend_path_if_dir() {
  local dir="$1"
  if [[ -d "$dir" && ":$PATH:" != *":$dir:"* ]]; then
    PATH="$dir:$PATH"
  fi
}

prepend_path_if_dir "$HOME/.cargo/bin"
prepend_path_if_dir "$HOME/.local/share/pnpm"
prepend_path_if_dir "$HOME/.local/share/mise/shims"
prepend_path_if_dir "$HOME/.local/bin"

if ! command -v pnpm >/dev/null 2>&1; then
  for nvm_root in "$HOME/.config/nvm/versions/node" "$HOME/.nvm/versions/node"; do
    if [[ -d "$nvm_root" ]]; then
      latest_node_bin="$(ls -1d "$nvm_root"/*/bin 2>/dev/null | sort -V | tail -n 1 || true)"
      if [[ -n "$latest_node_bin" ]]; then
        prepend_path_if_dir "$latest_node_bin"
        break
      fi
    fi
  done
fi
export PATH

check_native_toolchain() {
  local missing=0
  for cmd in node pnpm cargo rustc; do
    if command -v "$cmd" >/dev/null 2>&1; then
      printf '%s: %s (%s)\n' "$cmd" "$(command -v "$cmd")" "$("$cmd" --version 2>/dev/null | head -n 1)"
    else
      printf 'missing required tool: %s\n' "$cmd" >&2
      missing=1
    fi
  done
  if [[ "$missing" -ne 0 ]]; then
    printf 'Current PATH: %s\n' "$PATH" >&2
    return 1
  fi
}

MODE="native"
RUN_AFTER=0

usage() {
  cat <<'EOF'
Usage: ./scripts/build.sh [OPTIONS]

Build Dictator desktop release binary with live ASCII progress bar.

Options:
  --run        Build native desktop release and launch ./target/release/dictator-liberated-desktop
  --deb        Build Ubuntu / Linux Mint .deb package via scripts/build-ubuntu-deb.sh
  --arch       Build Arch Linux .pkg.tar.zst package via scripts/build-arch-pkg.sh
  --rpm        Build Fedora / DNF .rpm package via scripts/build-rpm.sh
  -h, --help   Show this help message

Examples:
  ./scripts/build.sh
  ./scripts/build.sh --run
  ./scripts/build.sh --deb
  ./scripts/build.sh --arch
  ./scripts/build.sh --rpm
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --deb)
      MODE="deb"
      shift
      ;;
    --arch)
      MODE="arch"
      shift
      ;;
    --rpm)
      MODE="rpm"
      shift
      ;;
    --run)
      RUN_AFTER=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      printf 'Unknown option: %s\n\n' "$1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

IS_TTY=0
if [[ -t 1 ]]; then
  IS_TTY=1
fi

USE_COLOR=1
if [[ -n "${NO_COLOR:-}" || "$IS_TTY" -eq 0 ]]; then
  USE_COLOR=0
fi

if [[ "$USE_COLOR" -eq 1 ]]; then
  C_RESET=$'\033[0m'
  C_BOLD=$'\033[1m'
  C_DIM=$'\033[2m'
  C_CYAN=$'\033[38;5;75m'
  C_VIOLET=$'\033[38;5;141m'
  C_GREEN=$'\033[38;5;78m'
  C_RED=$'\033[38;5;203m'
  C_GRAY=$'\033[38;5;242m'
  C_WHITE=$'\033[38;5;255m'
else
  C_RESET=""
  C_BOLD=""
  C_DIM=""
  C_CYAN=""
  C_VIOLET=""
  C_GREEN=""
  C_RED=""
  C_GRAY=""
  C_WHITE=""
fi

LOG_FILE="/tmp/dictator-liberated-build-$$.log"
: > "$LOG_FILE"

CHILD_PID=""
BUILD_START_TS="$(date +%s)"

cleanup() {
  if [[ -n "$CHILD_PID" ]] && kill -0 "$CHILD_PID" 2>/dev/null; then
    kill "$CHILD_PID" 2>/dev/null || true
    wait "$CHILD_PID" 2>/dev/null || true
  fi
  if [[ "$IS_TTY" -eq 1 ]]; then
    printf '\033[?25h'
  fi
}

trap cleanup EXIT INT TERM

if [[ "$IS_TTY" -eq 1 ]]; then
  printf '\033[?25l'
fi

fmt_elapsed() {
  local now secs mins rem
  now="$(date +%s)"
  secs=$((now - BUILD_START_TS))
  mins=$((secs / 60))
  rem=$((secs % 60))
  printf '%02d:%02d' "$mins" "$rem"
}

draw_bar() {
  local pct="$1"
  local spinner="$2"
  local label="$3"
  local width=28
  local filled empty i bar=""

  (( pct < 0 )) && pct=0
  (( pct > 100 )) && pct=100

  filled=$(( pct * width / 100 ))
  empty=$(( width - filled ))

  for (( i = 0; i < filled; i++ )); do
    bar+="█"
  done
  local rest=""
  for (( i = 0; i < empty; i++ )); do
    rest+="░"
  done

  if (( ${#label} > 38 )); then
    label="${label:0:35}..."
  fi

  local elapsed
  elapsed="$(fmt_elapsed)"

  if [[ "$IS_TTY" -eq 1 ]]; then
    printf '\r\033[K  %s[%s%s%s%s%s]%s %s%3d%%%s  %s%s%s  %s%-38s%s  %s%s%s' \
      "$C_GRAY" "$C_VIOLET" "$bar" "$C_GRAY" "$rest" "$C_GRAY" "$C_RESET" \
      "$C_BOLD$C_WHITE" "$pct" "$C_RESET" \
      "$C_CYAN" "$spinner" "$C_RESET" \
      "$C_WHITE" "$label" "$C_RESET" \
      "$C_DIM" "$elapsed" "$C_RESET"
  fi
}

print_step_done() {
  local label="$1"
  local dur="$2"
  if [[ "$IS_TTY" -eq 1 ]]; then
    printf '\r\033[K  %s✓%s  %s%-48s%s %s%s%s\n' \
      "$C_GREEN" "$C_RESET" "$C_WHITE" "$label" "$C_RESET" "$C_DIM" "$dur" "$C_RESET"
  else
    printf '  [OK] %s (%s)\n' "$label" "$dur"
  fi
}

print_step_fail() {
  local label="$1"
  if [[ "$IS_TTY" -eq 1 ]]; then
    printf '\r\033[K  %s✗%s  %s%s%s\n' "$C_RED" "$C_RESET" "$C_BOLD$C_RED" "$label" "$C_RESET"
  else
    printf '  [FAIL] %s\n' "$label"
  fi
}

extract_live_status() {
  local default_label="$1"
  local line=""
  line="$(tail -n 25 "$LOG_FILE" 2>/dev/null | grep -E 'Compiling |Finished |Bundling |Building |vite |transforming |rendering chunks|built in|dpkg-deb|rpmbuild|makepkg' | tail -n 1 || true)"
  if [[ -z "$line" ]]; then
    printf '%s' "$default_label"
    return
  fi
  line="$(printf '%s' "$line" | sed -E 's/\x1B\[[0-9;]*[mK]//g; s/^[[:space:]]+//; s/[[:space:]]+$//')"
  if [[ "$line" =~ Compiling[[:space:]]+([^[:space:]]+) ]]; then
    printf 'Compiling %s' "${BASH_REMATCH[1]}"
  elif [[ "$line" =~ Finished[[:space:]]+(.+) ]]; then
    printf 'Finished %s' "${BASH_REMATCH[1]}"
  elif [[ "$line" =~ built[[:space:]]+in[[:space:]]+(.+) ]]; then
    printf 'Frontend built in %s' "${BASH_REMATCH[1]}"
  elif [[ "$line" =~ dpkg-deb ]]; then
    printf 'Packaging .deb archive'
  elif [[ "$line" =~ rpmbuild ]]; then
    printf 'Packaging .rpm archive'
  elif [[ "$line" =~ makepkg ]]; then
    printf 'Packaging Arch archive'
  else
    printf '%s' "$line"
  fi
}

run_stage() {
  local title="$1"
  local start_pct="$2"
  local end_pct="$3"
  shift 3

  local stage_start
  stage_start="$(date +%s)"
  local stage_log_start
  stage_log_start="$(wc -l < "$LOG_FILE" 2>/dev/null || echo 0)"

  local frames=('⠋' '⠙' '⠹' '⠸' '⠼' '⠴' '⠦' '⠧' '⠇' '⠏')
  local frame_idx=0
  local current_pct="$start_pct"

  if [[ "$IS_TTY" -eq 0 ]]; then
    printf '==> %s...\n' "$title"
  fi

  "$@" >> "$LOG_FILE" 2>&1 &
  CHILD_PID=$!

  local tick=0
  while kill -0 "$CHILD_PID" 2>/dev/null; do
    tick=$((tick + 1))
    local live_label
    live_label="$(extract_live_status "$title")"

    # Smoothly advance progress based on compiled crate count + gentle asymptotic creep
    local compiled_count
    compiled_count="$(tail -n "+$((stage_log_start + 1))" "$LOG_FILE" 2>/dev/null | grep -c 'Compiling ' || true)"
    local span=$((end_pct - start_pct))
    if (( span > 1 )); then
      local target_pct="$start_pct"
      if (( compiled_count > 0 )); then
        local crate_bonus=$(( compiled_count * span / 180 ))
        target_pct=$(( start_pct + crate_bonus ))
      else
        target_pct=$(( start_pct + (tick / 6) ))
      fi
      if (( target_pct >= end_pct )); then
        target_pct=$(( end_pct - 1 ))
      fi
      if (( target_pct > current_pct )); then
        current_pct="$target_pct"
      fi
    fi

    draw_bar "$current_pct" "${frames[$frame_idx]}" "$live_label"
    frame_idx=$(( (frame_idx + 1) % ${#frames[@]} ))
    sleep 0.12
  done

  local rc=0
  wait "$CHILD_PID" || rc=$?
  CHILD_PID=""

  local stage_end dur_s dur_fmt
  stage_end="$(date +%s)"
  dur_s=$((stage_end - stage_start))
  dur_fmt="$(printf '%02d:%02d' $((dur_s / 60)) $((dur_s % 60)))"

  if [[ "$rc" -ne 0 ]]; then
    print_step_fail "$title (exit $rc)"
    printf '\n%sLast 35 log lines (%s):%s\n' "$C_RED$C_BOLD" "$LOG_FILE" "$C_RESET" >&2
    printf '%s──────────────────────────────────────────────────────────────%s\n' "$C_GRAY" "$C_RESET" >&2
    tail -n 35 "$LOG_FILE" >&2 || true
    printf '%s──────────────────────────────────────────────────────────────%s\n' "$C_GRAY" "$C_RESET" >&2
    exit "$rc"
  fi

  print_step_done "$title" "$dur_fmt"
}

TARGET_LABEL="Native Linux Release (tauri --no-bundle)"
if [[ "$MODE" == "deb" ]]; then
  TARGET_LABEL="Ubuntu / Linux Mint .deb (Docker)"
elif [[ "$MODE" == "arch" ]]; then
  TARGET_LABEL="Arch Linux .pkg.tar.zst (Docker)"
elif [[ "$MODE" == "rpm" ]]; then
  TARGET_LABEL="Fedora / DNF .rpm (Docker)"
fi

printf '\n'
printf '  %s╭──────────────────────────────────────────────────────────────╮%s\n' "$C_GRAY" "$C_RESET"
printf '  %s│%s  %sDICTATOR DESKTOP BUILDER%s                                    %s│%s\n' "$C_GRAY" "$C_RESET" "$C_BOLD$C_WHITE" "$C_RESET" "$C_GRAY" "$C_RESET"
printf '  %s│%s  %s%-58s%s  %s│%s\n' "$C_GRAY" "$C_RESET" "$C_CYAN" "$TARGET_LABEL" "$C_RESET" "$C_GRAY" "$C_RESET"
printf '  %s╰──────────────────────────────────────────────────────────────╯%s\n\n' "$C_GRAY" "$C_RESET"

if [[ "$MODE" == "deb" ]]; then
  run_stage "Checking Docker / Podman builder" 0 8 bash -c 'command -v docker >/dev/null 2>&1 || command -v podman >/dev/null 2>&1'
  run_stage "Building Ubuntu/Mint .deb package" 8 98 bash scripts/build-ubuntu-deb.sh
  draw_bar 100 "✓" "Build complete"
  printf '\n\n'

  DEB_PATH="$(ls -t dist/deb/Dictator_*.deb 2>/dev/null | head -n 1 || true)"
  DEB_SIZE="?"
  if [[ -n "$DEB_PATH" && -f "$DEB_PATH" ]]; then
    DEB_SIZE="$(du -h "$DEB_PATH" | awk '{print $1}')"
  fi

  printf '  %s╭──────────────────────────────────────────────────────────────╮%s\n' "$C_GREEN" "$C_RESET"
  printf '  %s│%s  %s✓ .deb package ready%s  %s(%s total)%s\n' "$C_GREEN" "$C_RESET" "$C_BOLD$C_GREEN" "$C_RESET" "$C_DIM" "$(fmt_elapsed)" "$C_RESET"
  printf '  %s│%s  Output: %s%s%s (%s)\n' "$C_GREEN" "$C_RESET" "$C_WHITE" "${DEB_PATH:-dist/deb/}" "$C_RESET" "$DEB_SIZE"
  printf '  %s╰──────────────────────────────────────────────────────────────╯%s\n\n' "$C_GREEN" "$C_RESET"
  exit 0
fi

if [[ "$MODE" == "arch" ]]; then
  run_stage "Checking Docker / Podman builder" 0 8 bash -c 'command -v docker >/dev/null 2>&1 || command -v podman >/dev/null 2>&1'
  run_stage "Building Arch Linux package" 8 98 bash scripts/build-arch-pkg.sh
  draw_bar 100 "✓" "Build complete"
  printf '\n\n'

  ARCH_PKG_PATH="$(ls -t dist/arch/dictator-liberated-desktop-*.pkg.tar.zst 2>/dev/null | head -n 1 || true)"
  ARCH_PKG_SIZE="?"
  if [[ -n "$ARCH_PKG_PATH" && -f "$ARCH_PKG_PATH" ]]; then
    ARCH_PKG_SIZE="$(du -h "$ARCH_PKG_PATH" | awk '{print $1}')"
  fi

  printf '  %s╭──────────────────────────────────────────────────────────────╮%s\n' "$C_GREEN" "$C_RESET"
  printf '  %s│%s  %s✓ Arch package ready%s  %s(%s total)%s\n' "$C_GREEN" "$C_RESET" "$C_BOLD$C_GREEN" "$C_RESET" "$C_DIM" "$(fmt_elapsed)" "$C_RESET"
  printf '  %s│%s  Output: %s%s%s (%s)\n' "$C_GREEN" "$C_RESET" "$C_WHITE" "${ARCH_PKG_PATH:-dist/arch/}" "$C_RESET" "$ARCH_PKG_SIZE"
  printf '  %s╰──────────────────────────────────────────────────────────────╯%s\n\n' "$C_GREEN" "$C_RESET"
  exit 0
fi

if [[ "$MODE" == "rpm" ]]; then
  run_stage "Checking Docker / Podman builder" 0 8 bash -c 'command -v docker >/dev/null 2>&1 || command -v podman >/dev/null 2>&1'
  run_stage "Building Fedora/DNF .rpm package" 8 98 bash scripts/build-rpm.sh
  draw_bar 100 "✓" "Build complete"
  printf '\n\n'

  RPM_PATH="$(ls -t dist/rpm/dictator-liberated-desktop-*.rpm 2>/dev/null | head -n 1 || true)"
  RPM_SIZE="?"
  if [[ -n "$RPM_PATH" && -f "$RPM_PATH" ]]; then
    RPM_SIZE="$(du -h "$RPM_PATH" | awk '{print $1}')"
  fi

  printf '  %s╭──────────────────────────────────────────────────────────────╮%s\n' "$C_GREEN" "$C_RESET"
  printf '  %s│%s  %s✓ .rpm package ready%s  %s(%s total)%s\n' "$C_GREEN" "$C_RESET" "$C_BOLD$C_GREEN" "$C_RESET" "$C_DIM" "$(fmt_elapsed)" "$C_RESET"
  printf '  %s│%s  Output: %s%s%s (%s)\n' "$C_GREEN" "$C_RESET" "$C_WHITE" "${RPM_PATH:-dist/rpm/}" "$C_RESET" "$RPM_SIZE"
  printf '  %s╰──────────────────────────────────────────────────────────────╯%s\n\n' "$C_GREEN" "$C_RESET"
  exit 0
fi

run_stage "Checking toolchain (node, pnpm, cargo)" 0 6 check_native_toolchain
run_stage "Building @dictator-liberated/design-tokens" 6 14 pnpm --filter @dictator-liberated/design-tokens build
run_stage "Building @dictator-liberated/i18n" 14 22 pnpm --filter @dictator-liberated/i18n build
run_stage "Typechecking @dictator-liberated/desktop" 22 34 pnpm --filter @dictator-liberated/desktop typecheck
run_stage "Compiling Dictator desktop release" 34 99 env CARGO_TERM_PROGRESS_WHEN=never pnpm --filter @dictator-liberated/desktop tauri build --no-bundle

draw_bar 100 "✓" "Build complete"
printf '\n\n'

BIN_PATH="$ROOT_DIR/target/release/dictator-liberated-desktop"
BIN_SIZE="?"
if [[ -f "$BIN_PATH" ]]; then
  BIN_SIZE="$(du -h "$BIN_PATH" | awk '{print $1}')"
fi

printf '  %s╭──────────────────────────────────────────────────────────────╮%s\n' "$C_GREEN" "$C_RESET"
printf '  %s│%s  %s✓ Build succeeded%s  %s(%s total)%s\n' "$C_GREEN" "$C_RESET" "$C_BOLD$C_GREEN" "$C_RESET" "$C_DIM" "$(fmt_elapsed)" "$C_RESET"
printf '  %s│%s  Binary: %s%s%s (%s)\n' "$C_GREEN" "$C_RESET" "$C_WHITE" "$BIN_PATH" "$C_RESET" "$BIN_SIZE"
printf '  %s│%s  Run:    %s./target/release/dictator-liberated-desktop%s\n' "$C_GREEN" "$C_RESET" "$C_CYAN" "$C_RESET"
printf '  %s╰──────────────────────────────────────────────────────────────╯%s\n\n' "$C_GREEN" "$C_RESET"

if [[ "$RUN_AFTER" -eq 1 && -x "$BIN_PATH" ]]; then
  printf '  %sLaunching Dictator...%s\n' "$C_CYAN" "$C_RESET"
  exec "$BIN_PATH"
fi
