#!/bin/sh
set -e

case "${1:-}" in
  configure)
    # 1. Load vhost_vsock kernel module (best-effort; may be unavailable in containers)
    if command -v modprobe >/dev/null 2>&1; then
      modprobe vhost_vsock >/dev/null 2>&1 || true
    fi

    # 2. Reload udev rules so /dev/vhost-vsock gets GROUP="kvm", MODE="0660"
    if command -v udevadm >/dev/null 2>&1 && [ -S /run/udev/control ]; then
      udevadm control --reload-rules >/dev/null 2>&1 || true
      udevadm trigger --subsystem-match=misc --sysname-match=vhost-vsock >/dev/null 2>&1 || true
    fi

    # 3. Resolve installing desktop user (SUDO_USER -> PKEXEC_UID -> UID 1000)
    TARGET_USER="${SUDO_USER:-}"
    if [ -z "$TARGET_USER" ] && [ -n "${PKEXEC_UID:-}" ]; then
      TARGET_USER="$(getent passwd "$PKEXEC_UID" | cut -d: -f1 || true)"
    fi
    if [ -z "$TARGET_USER" ]; then
      TARGET_USER="$(getent passwd 1000 | cut -d: -f1 || true)"
    fi

    if [ -n "$TARGET_USER" ] && [ "$TARGET_USER" != "root" ] && id "$TARGET_USER" >/dev/null 2>&1; then
      # 4a. Grant KVM / vhost-vsock group membership
      if getent group kvm >/dev/null 2>&1 && command -v usermod >/dev/null 2>&1; then
        if ! id -nG "$TARGET_USER" | tr ' ' '\n' | grep -qx kvm; then
          if usermod -aG kvm "$TARGET_USER" >/dev/null 2>&1; then
            echo ""
            echo "========================================================================"
            echo " Dictator installed!"
            echo " Added user '$TARGET_USER' to the 'kvm' group for Agent VM acceleration."
            echo " Please log out and log back in once (or reboot) before launching"
            echo " Dictator so KVM/vsock permissions take effect."
            echo "========================================================================"
            echo ""
          fi
        fi
      fi

      # 4b. Install Desktop shortcut only if the user has an existing Desktop directory
      USER_HOME="$(getent passwd "$TARGET_USER" | cut -d: -f6 || true)"
      USER_HOME_NORM="${USER_HOME%/}"
      if [ -n "$USER_HOME_NORM" ] && [ -d "$USER_HOME_NORM" ] && [ -f /usr/share/applications/dictator-liberated-desktop.desktop ]; then
        DESKTOP_DIR=""
        if command -v xdg-user-dir >/dev/null 2>&1 && command -v su >/dev/null 2>&1; then
          DESKTOP_DIR="$(HOME="$USER_HOME_NORM" XDG_CONFIG_HOME="${USER_HOME_NORM}/.config" su -s /bin/sh "$TARGET_USER" -c 'xdg-user-dir DESKTOP' 2>/dev/null || true)"
        fi
        DESKTOP_DIR="${DESKTOP_DIR%/}"
        if [ -z "$DESKTOP_DIR" ] || [ "$DESKTOP_DIR" = "$USER_HOME_NORM" ]; then
          DESKTOP_DIR="${USER_HOME_NORM}/Desktop"
        fi
        if [ -n "$DESKTOP_DIR" ] && [ "$DESKTOP_DIR" != "$USER_HOME_NORM" ] && [ -d "$DESKTOP_DIR" ]; then
          DESKTOP_SHORTCUT="${DESKTOP_DIR}/dictator-liberated-desktop.desktop"
          if cp -f /usr/share/applications/dictator-liberated-desktop.desktop "$DESKTOP_SHORTCUT" >/dev/null 2>&1; then
            TARGET_GROUP="$(id -gn "$TARGET_USER" 2>/dev/null || true)"
            if [ -n "$TARGET_GROUP" ]; then
              chown "${TARGET_USER}:${TARGET_GROUP}" "$DESKTOP_SHORTCUT" >/dev/null 2>&1 || true
            fi
            chmod 0755 "$DESKTOP_SHORTCUT" >/dev/null 2>&1 || true
            if command -v gio >/dev/null 2>&1; then
              TARGET_UID="$(id -u "$TARGET_USER" 2>/dev/null || true)"
              if [ -n "$TARGET_UID" ] && [ -S "/run/user/${TARGET_UID}/bus" ] && command -v su >/dev/null 2>&1; then
                su -s /bin/sh "$TARGET_USER" -c 'XDG_RUNTIME_DIR="$1" DBUS_SESSION_BUS_ADDRESS="$2" exec gio set "$3" metadata::trusted true' _ "/run/user/${TARGET_UID}" "unix:path=/run/user/${TARGET_UID}/bus" "$DESKTOP_SHORTCUT" >/dev/null 2>&1 || true
              else
                gio set "$DESKTOP_SHORTCUT" metadata::trusted true >/dev/null 2>&1 || true
              fi
            fi
          fi
        fi
      fi
    fi

    # 5. Refresh desktop & icon caches (best-effort)
    if command -v update-desktop-database >/dev/null 2>&1 && [ -d /usr/share/applications ]; then
      update-desktop-database -q /usr/share/applications >/dev/null 2>&1 || true
    fi
    if command -v gtk-update-icon-cache >/dev/null 2>&1 && [ -d /usr/share/icons/hicolor ]; then
      gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor >/dev/null 2>&1 || true
    fi
    ;;
esac

exit 0
