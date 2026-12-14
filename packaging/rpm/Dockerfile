ARG FEDORA_VERSION=41
FROM fedora:${FEDORA_VERSION}

ARG NODE_VERSION=22.14.0
ARG PNPM_VERSION=10.33.0

ENV RUSTUP_HOME=/usr/local/rustup \
    CARGO_HOME=/usr/local/cargo \
    PATH="/usr/local/cargo/bin:/usr/local/node/bin:${PATH}"

RUN dnf -y install --allowerasing \
      ca-certificates \
      curl \
      tar \
      xz \
      git \
      gcc \
      gcc-c++ \
      make \
      pkgconfig \
      binutils \
      findutils \
      file \
      patchelf \
      rsync \
      rpm-build \
      rpmdevtools \
      webkit2gtk4.1-devel \
      gtk3-devel \
      libayatana-appindicator-gtk3-devel \
      librsvg2-devel \
      openssl-devel \
    && dnf clean all

# Install Node.js LTS + exact pnpm version
RUN curl -fsSL "https://nodejs.org/dist/v${NODE_VERSION}/node-v${NODE_VERSION}-linux-x64.tar.xz" -o /tmp/node.tar.xz \
    && mkdir -p /usr/local/node \
    && tar -xJf /tmp/node.tar.xz --strip-components=1 -C /usr/local/node \
    && rm -f /tmp/node.tar.xz \
    && corepack enable \
    && corepack prepare "pnpm@${PNPM_VERSION}" --activate

# Install Rust stable toolchain
RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
      | sh -s -- -y --profile minimal --default-toolchain stable --no-modify-path \
    && rustc --version \
    && cargo --version

COPY build-in-container.sh /usr/local/bin/build-in-container.sh
RUN chmod 0755 /usr/local/bin/build-in-container.sh

ENTRYPOINT ["/usr/local/bin/build-in-container.sh"]
