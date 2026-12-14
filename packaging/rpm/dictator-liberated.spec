%global debug_package %{nil}

Name:           dictator-liberated-desktop
Version:        1.0.0
Release:        1%{?dist}
Summary:        Voice-first desktop AI assistant with isolated Agent VM
License:        Apache-2.0
URL:            https://github.com/Normahub/dictator-liberated
ExclusiveArch:  x86_64

Source0:        %{name}-%{version}.tar.gz

Requires:       webkit2gtk4.1
Requires:       gtk3
Requires:       libayatana-appindicator-gtk3
Requires:       openssl-libs
Requires:       qemu-system-x86-core
Requires:       qemu-img
Requires:       edk2-ovmf
Requires:       xorriso
Requires:       zstd
Requires:       pipewire-utils
Requires:       pulseaudio-utils
Requires:       wl-clipboard
Requires:       wtype
Requires:       xclip
Requires:       xdotool
Requires:       xdg-utils
Requires:       libnotify
Requires:       ca-certificates

Recommends:     gtk-layer-shell
Recommends:     gnome-keyring
Recommends:     ffmpeg-free
Recommends:     zenity
Recommends:     wmctrl

%description
Dictator is a desktop AI assistant with offline Whisper voice dictation,
Telegram integration, explicit approval prompts, and an isolated Linux Agent VM.

%prep
%setup -q

%build
# Binary is pre-built via `pnpm --filter @dictator-liberated/desktop tauri build --no-bundle`

%install
rm -rf %{buildroot}

install -Dm0755 dictator-liberated-desktop %{buildroot}%{_bindir}/dictator-liberated-desktop
install -Dm0644 dictator-liberated-desktop.desktop %{buildroot}%{_datadir}/applications/dictator-liberated-desktop.desktop

install -Dm0644 icons/32x32.png %{buildroot}%{_datadir}/icons/hicolor/32x32/apps/dictator-liberated-desktop.png
install -Dm0644 icons/32x32.png %{buildroot}%{_datadir}/icons/hicolor/32x32/apps/app.dictator-liberated.desktop.png
install -Dm0644 icons/128x128.png %{buildroot}%{_datadir}/icons/hicolor/128x128/apps/dictator-liberated-desktop.png
install -Dm0644 icons/128x128.png %{buildroot}%{_datadir}/icons/hicolor/128x128/apps/app.dictator-liberated.desktop.png
install -Dm0644 icons/128x128@2x.png %{buildroot}%{_datadir}/icons/hicolor/256x256/apps/dictator-liberated-desktop.png
install -Dm0644 icons/128x128@2x.png %{buildroot}%{_datadir}/icons/hicolor/256x256/apps/app.dictator-liberated.desktop.png
install -Dm0644 icons/icon.png %{buildroot}%{_datadir}/icons/hicolor/512x512/apps/dictator-liberated-desktop.png
install -Dm0644 icons/icon.png %{buildroot}%{_datadir}/icons/hicolor/512x512/apps/app.dictator-liberated.desktop.png

install -Dm0644 dictator-liberated-vsock.conf %{buildroot}/usr/lib/modules-load.d/dictator-liberated-vsock.conf
install -Dm0644 99-dictator-liberated-vsock.rules %{buildroot}/usr/lib/udev/rules.d/99-dictator-liberated-vsock.rules

%post
if command -v modprobe >/dev/null 2>&1; then
  modprobe vhost_vsock >/dev/null 2>&1 || :
fi

if command -v udevadm >/dev/null 2>&1; then
  udevadm control --reload-rules >/dev/null 2>&1 || :
  udevadm trigger --subsystem-match=misc --sysname-match=vhost-vsock >/dev/null 2>&1 || :
fi

TARGET_USER="${SUDO_USER:-}"
if [ -z "$TARGET_USER" ] && [ -n "${PKEXEC_UID:-}" ]; then
  TARGET_USER="$(getent passwd "$PKEXEC_UID" | cut -d: -f1 || :)"
fi
if [ -z "$TARGET_USER" ]; then
  TARGET_USER="$(getent passwd 1000 | cut -d: -f1 || :)"
fi

if [ -n "$TARGET_USER" ] && [ "$TARGET_USER" != "root" ] && id "$TARGET_USER" >/dev/null 2>&1; then
  if getent group kvm >/dev/null 2>&1; then
    if ! id -nG "$TARGET_USER" | tr ' ' '\n' | grep -qx kvm; then
      usermod -aG kvm "$TARGET_USER" >/dev/null 2>&1 || :
    fi
  fi

  USER_HOME="$(getent passwd "$TARGET_USER" | cut -d: -f6 | sed 's:/*$::' || :)"
  if [ -n "$USER_HOME" ] && [ -d "$USER_HOME" ] && [ -f /usr/share/applications/dictator-liberated-desktop.desktop ]; then
    DESKTOP_DIR=""
    if command -v xdg-user-dir >/dev/null 2>&1 && command -v su >/dev/null 2>&1; then
      DESKTOP_DIR="$(HOME="$USER_HOME" XDG_CONFIG_HOME="${USER_HOME}/.config" su -s /bin/sh "$TARGET_USER" -c 'xdg-user-dir DESKTOP' 2>/dev/null | sed 's:/*$::' || :)"
    fi
    if [ -z "$DESKTOP_DIR" ] || [ "$DESKTOP_DIR" = "$USER_HOME" ]; then
      DESKTOP_DIR="${USER_HOME}/Desktop"
    fi
    if [ -n "$DESKTOP_DIR" ] && [ "$DESKTOP_DIR" != "$USER_HOME" ] && [ -d "$DESKTOP_DIR" ]; then
      DESKTOP_SHORTCUT="${DESKTOP_DIR}/dictator-liberated-desktop.desktop"
      if cp -f /usr/share/applications/dictator-liberated-desktop.desktop "$DESKTOP_SHORTCUT" >/dev/null 2>&1; then
        TARGET_GROUP="$(id -gn "$TARGET_USER" 2>/dev/null || :)"
        if [ -n "$TARGET_GROUP" ]; then
          chown "${TARGET_USER}:${TARGET_GROUP}" "$DESKTOP_SHORTCUT" >/dev/null 2>&1 || :
        fi
        chmod 0755 "$DESKTOP_SHORTCUT" >/dev/null 2>&1 || :
        if command -v gio >/dev/null 2>&1; then
          TARGET_UID="$(id -u "$TARGET_USER" 2>/dev/null || :)"
          if [ -n "$TARGET_UID" ] && [ -S "/run/user/${TARGET_UID}/bus" ] && command -v su >/dev/null 2>&1; then
            su -s /bin/sh "$TARGET_USER" -c 'XDG_RUNTIME_DIR="$1" DBUS_SESSION_BUS_ADDRESS="$2" exec gio set "$3" metadata::trusted true' _ "/run/user/${TARGET_UID}" "unix:path=/run/user/${TARGET_UID}/bus" "$DESKTOP_SHORTCUT" >/dev/null 2>&1 || :
          else
            gio set "$DESKTOP_SHORTCUT" metadata::trusted true >/dev/null 2>&1 || :
          fi
        fi
      fi
    fi
  fi
fi

if command -v update-desktop-database >/dev/null 2>&1 && [ -d /usr/share/applications ]; then
  update-desktop-database -q /usr/share/applications >/dev/null 2>&1 || :
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1 && [ -d /usr/share/icons/hicolor ]; then
  gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor >/dev/null 2>&1 || :
fi
exit 0

%postun
if [ "${1:-0}" -eq 0 ]; then
  TARGET_USER="${SUDO_USER:-}"
  if [ -z "$TARGET_USER" ] && [ -n "${PKEXEC_UID:-}" ]; then
    TARGET_USER="$(getent passwd "$PKEXEC_UID" | cut -d: -f1 || :)"
  fi
  if [ -z "$TARGET_USER" ]; then
    TARGET_USER="$(getent passwd 1000 | cut -d: -f1 || :)"
  fi

  if [ -n "$TARGET_USER" ] && [ "$TARGET_USER" != "root" ] && id "$TARGET_USER" >/dev/null 2>&1; then
    USER_HOME="$(getent passwd "$TARGET_USER" | cut -d: -f6 | sed 's:/*$::' || :)"
    if [ -n "$USER_HOME" ] && [ -d "$USER_HOME" ]; then
      DESKTOP_DIR=""
      if command -v xdg-user-dir >/dev/null 2>&1 && command -v su >/dev/null 2>&1; then
        DESKTOP_DIR="$(HOME="$USER_HOME" XDG_CONFIG_HOME="${USER_HOME}/.config" su -s /bin/sh "$TARGET_USER" -c 'xdg-user-dir DESKTOP' 2>/dev/null | sed 's:/*$::' || :)"
      fi
      if [ -z "$DESKTOP_DIR" ] || [ "$DESKTOP_DIR" = "$USER_HOME" ]; then
        DESKTOP_DIR="${USER_HOME}/Desktop"
      fi
      if [ -n "$DESKTOP_DIR" ] && [ "$DESKTOP_DIR" != "$USER_HOME" ] && [ -d "$DESKTOP_DIR" ]; then
        rm -f "${DESKTOP_DIR}/dictator-liberated-desktop.desktop" >/dev/null 2>&1 || :
      fi
    fi
  fi
fi

if command -v update-desktop-database >/dev/null 2>&1 && [ -d /usr/share/applications ]; then
  update-desktop-database -q /usr/share/applications >/dev/null 2>&1 || :
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1 && [ -d /usr/share/icons/hicolor ]; then
  gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor >/dev/null 2>&1 || :
fi
exit 0

%files
%{_bindir}/dictator-liberated-desktop
%{_datadir}/applications/dictator-liberated-desktop.desktop
%{_datadir}/icons/hicolor/32x32/apps/dictator-liberated-desktop.png
%{_datadir}/icons/hicolor/32x32/apps/app.dictator-liberated.desktop.png
%{_datadir}/icons/hicolor/128x128/apps/dictator-liberated-desktop.png
%{_datadir}/icons/hicolor/128x128/apps/app.dictator-liberated.desktop.png
%{_datadir}/icons/hicolor/256x256/apps/dictator-liberated-desktop.png
%{_datadir}/icons/hicolor/256x256/apps/app.dictator-liberated.desktop.png
%{_datadir}/icons/hicolor/512x512/apps/dictator-liberated-desktop.png
%{_datadir}/icons/hicolor/512x512/apps/app.dictator-liberated.desktop.png
/usr/lib/modules-load.d/dictator-liberated-vsock.conf
/usr/lib/udev/rules.d/99-dictator-liberated-vsock.rules

%changelog
* Mon Dec 14 2026 NormaHub <dev@normahub.cc> - 1.0.0-1
- Dictator 1.0.0 production release

* Mon Dec 07 2026 NormaHub <dev@normahub.cc> - 0.5.3-1
- Initial Fedora/DNF RPM package for Dictator Desktop
