#!/bin/sh
set -e

case "${1:-}" in
  remove|purge)
    TARGET_USER="${SUDO_USER:-}"
    if [ -z "$TARGET_USER" ] && [ -n "${PKEXEC_UID:-}" ]; then
      TARGET_USER="$(getent passwd "$PKEXEC_UID" | cut -d: -f1 || true)"
    fi
    if [ -z "$TARGET_USER" ]; then
      TARGET_USER="$(getent passwd 1000 | cut -d: -f1 || true)"
    fi

    if [ -n "$TARGET_USER" ] && [ "$TARGET_USER" != "root" ] && id "$TARGET_USER" >/dev/null 2>&1; then
      USER_HOME="$(getent passwd "$TARGET_USER" | cut -d: -f6 || true)"
      USER_HOME_NORM="${USER_HOME%/}"
      if [ -n "$USER_HOME_NORM" ] && [ -d "$USER_HOME_NORM" ]; then
        DESKTOP_DIR=""
        if command -v xdg-user-dir >/dev/null 2>&1 && command -v su >/dev/null 2>&1; then
          DESKTOP_DIR="$(HOME="$USER_HOME_NORM" XDG_CONFIG_HOME="${USER_HOME_NORM}/.config" su -s /bin/sh "$TARGET_USER" -c 'xdg-user-dir DESKTOP' 2>/dev/null || true)"
        fi
        DESKTOP_DIR="${DESKTOP_DIR%/}"
        if [ -z "$DESKTOP_DIR" ] || [ "$DESKTOP_DIR" = "$USER_HOME_NORM" ]; then
          DESKTOP_DIR="${USER_HOME_NORM}/Desktop"
        fi
        if [ -n "$DESKTOP_DIR" ] && [ "$DESKTOP_DIR" != "$USER_HOME_NORM" ] && [ -d "$DESKTOP_DIR" ]; then
          rm -f "${DESKTOP_DIR}/dictator-liberated-desktop.desktop" >/dev/null 2>&1 || true
        fi
        rm -f "${USER_HOME_NORM}/.config/autostart/dictator-liberated-desktop.desktop" >/dev/null 2>&1 || true
      fi
    fi

    if command -v update-desktop-database >/dev/null 2>&1 && [ -d /usr/share/applications ]; then
      update-desktop-database -q /usr/share/applications >/dev/null 2>&1 || true
    fi
    if command -v gtk-update-icon-cache >/dev/null 2>&1 && [ -d /usr/share/icons/hicolor ]; then
      gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor >/dev/null 2>&1 || true
    fi
    ;;
esac

exit 0
