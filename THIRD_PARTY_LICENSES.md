# Third-Party Licenses & Open-Source Attribution

`Dictator Liberated` (`Copyright 2026 Norma Contributors (Dictator Liberated)`) is licensed under the **Apache License 2.0** (see [`LICENSE`](LICENSE) and [`NOTICE`](NOTICE)).

During packaging, runtime provisioning, or compilation, Dictator Liberated interacts with or fetches independent third-party software components listed below. Each third-party component remains governed strictly by its own upstream license.

---

## 1. Runtime, Virtualization & Provisioned Guest Components (`guest/sources.manifest.json`)

> **GPLv2 Mere Aggregation & Source Offer Notice (QEMU):**  
> QEMU (`GPL-2.0-only`) is executed strictly as an independent external binary across OS process, `VSOCK`, SLIRP, and RFB/VNC boundaries and is **never statically or dynamically linked** into Dictator Liberated's Rust or frontend code. Any distribution alongside platform installers constitutes *mere aggregation* of independent works. Corresponding upstream QEMU source tarballs are always available from [`https://download.qemu.org/`](https://download.qemu.org/).

| Component | Role in Dictator | License | Upstream Source / Origin |
| :--- | :--- | :--- | :--- |
| **QEMU** (`qemu-system-x86_64`, `qemu-img`) | Hardware-isolated x86_64 VM hypervisor (`KVM` on Linux, `WHPX`/`TCG` on Windows) | `GPL-2.0-only` (*mere aggregation*) | [download.qemu.org](https://download.qemu.org/) |
| **OVMF / TianoCore EDK2** (`edk2-x86_64-code.fd`) | UEFI virtual firmware for guest VM | `BSD-2-Clause-Patent` | [tianocore/edk2](https://github.com/tianocore/edk2) |
| **Debian 13 (Trixie) Cloud Image** | Isolated Linux guest OS base image (checksum-verified `SHA512SUMS`) | `DFSG / Debian Free Software` | [cloud.debian.org](https://cloud.debian.org/images/cloud/trixie/latest/) |
| **NousResearch Hermes Agent** | In-VM agent runtime reachable over `VSOCK 8642` | Upstream OSS license (check upstream repo) | [NousResearch/hermes-agent](https://github.com/NousResearch/hermes-agent) |
| **Systran `faster-whisper`** | Optional offline CTranslate2 Whisper speech-to-text engine inside VM | `MIT` | [Systran/faster-whisper](https://github.com/Systran/faster-whisper) |
| **`dkaraush/tinyasr`** | Lightweight offline CPU speech-to-text engine inside VM (`VSOCK 8644`) | Upstream OSS license (check upstream repo) | [dkaraush/tinyasr](https://github.com/dkaraush/tinyasr) |
| **`snakers4/silero-vad`** (`silero_vad.onnx`) | Local voice activity detection weights | `MIT` | [snakers4/silero-vad](https://github.com/snakers4/silero-vad) |
| **Node.js 22 LTS** (`v22.14.0`) | Guest runtime dependency (`SHASUMS256.txt` verified) | `MIT` | [nodejs.org](https://nodejs.org/dist/v22.14.0/) |
| **`astral-sh/uv`** (`v0.6.14`) | Fast Python package manager inside VM | `Apache-2.0` / `MIT` | [astral-sh/uv](https://github.com/astral-sh/uv) |
| **`zstd` (`facebook/zstd`)** (`v1.5.7`) | Layer decompression utility on Windows host setup | `BSD-3-Clause` / `GPL-2.0` (dual) | [facebook/zstd](https://github.com/facebook/zstd) |
| **FFmpeg (BtbN Builds)** | Optional audio/media tooling inside guest | `LGPL-2.1+` / `GPL-2.0+` (depending on build) | [BtbN/FFmpeg-Builds](https://github.com/BtbN/FFmpeg-Builds/releases) |
| **Microsoft VC++ Redistributable (x64)** | Windows native runtime prerequisites | Proprietary Microsoft EULA (downloaded only when needed on Windows) | [aka.ms/vs/17/release/vc_redist.x64.exe](https://aka.ms/vs/17/release/vc_redist.x64.exe) |

---

## 2. Core Rust Crates & Frontend Packages (`Cargo.toml` & `apps/desktop/package.json`)

The complete transitive dependency graph is recorded in [`Cargo.lock`](Cargo.lock) and `pnpm-lock.yaml`. Key foundational dependencies include:

| Package / Crate | Domain | License |
| :--- | :--- | :--- |
| **Tauri v2** (`tauri`, `@tauri-apps/api`, `@tauri-apps/cli`) | Cross-platform desktop shell & IPC | `Apache-2.0` / `MIT` |
| **React 19** (`react`, `react-dom`) & **Vite** | Desktop UI runtime & bundler | `MIT` |
| **Tokio** (`tokio`) | Async Rust runtime | `MIT` |
| **Reqwest** (`reqwest`, `rustls-tls`) | TLS HTTP client & host proxy | `MIT` / `Apache-2.0` |
| **Grammers** | Rust MTProto library for opt-in personal Telegram bridge | `MIT` / `Apache-2.0` |
| **`ed25519-dalek`** | Ed25519 signature verification for updates/manifests | `BSD-3-Clause` |
| **`zeroize`** | Explicit memory zeroing for secret material | `Apache-2.0` / `MIT` |
| **`tiny-skia`** & **`fontdue`** | Minimal native software rendering & overlay typography | `BSD-3-Clause` / `MIT` / `Apache-2.0` |
| **`wayland-client`** & **`zbus`** | Linux Wayland / XDG Portal / D-Bus Secret Service integration | `MIT` |

If any attribution entry needs clarification or correction, please open a documentation issue or contact `security@normahub.cc`.