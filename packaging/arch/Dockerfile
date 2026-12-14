FROM archlinux:latest

ARG PNPM_VERSION=10.33.0

ENV RUSTUP_HOME=/usr/local/rustup \
    CARGO_HOME=/usr/local/cargo \
    COREPACK_HOME=/usr/local/share/corepack \
    COREPACK_ENABLE_DOWNLOAD_PROMPT=0 \
    PATH="/usr/local/cargo/bin:/usr/local/bin:${PATH}"

RUN pacman -Syu --noconfirm --needed \
      base-devel \
      git \
      rsync \
      curl \
      rustup \
      nodejs \
      corepack \
      webkit2gtk-4.1 \
      gtk3 \
      libayatana-appindicator \
      librsvg \
      openssl \
      patchelf \
      libpulse \
      qemu-system-x86 \
      qemu-img \
      edk2-ovmf \
      libisoburn \
      zstd \
      pipewire \
      wl-clipboard \
      wtype \
      xclip \
      xdotool \
      xdg-utils \
      libnotify \
      ca-certificates \
    && rm -rf /var/cache/pacman/pkg/*

RUN rustup default stable \
    && rustc --version \
    && cargo --version

RUN mkdir -p "${COREPACK_HOME}" \
    && corepack enable --install-directory /usr/local/bin \
    && corepack prepare "pnpm@${PNPM_VERSION}" --activate \
    && pnpm --version

RUN useradd -m -s /bin/bash builder \
    && mkdir -p /build /cache/target /cache/pnpm-store /out "${CARGO_HOME}" "${RUSTUP_HOME}" \
    && chmod -R a+rX "${RUSTUP_HOME}" "${COREPACK_HOME}" \
    && chown -R builder:builder /build /cache /out "${CARGO_HOME}"

COPY build-in-container.sh /usr/local/bin/build-in-container.sh
RUN chmod 0755 /usr/local/bin/build-in-container.sh

ENTRYPOINT ["/usr/local/bin/build-in-container.sh"]
