<div align="center">

<h1>Dictator Liberated</h1>

**English** · [简体中文](docs/i18n/README.zh-CN.md) · [Русский](docs/i18n/README.ru.md) · [日本語](docs/i18n/README.ja.md)

<p>
  <strong>Open-source clean-room alternative to Telegram Dictator for Linux &amp; Windows, built with Rust and Tauri v2: isolated QEMU/KVM &amp; WHPX Linux VM, zero-secret host proxy, live in-chat VNC, 100% offline Whisper speech-to-text, Host MCP, Telegram bridge, and BYOM (Ollama, LM Studio, or any OpenAI-compatible API).</strong>
  <br>
  <sub>Created by <strong>Norma</strong> (<a href="https://normahub.cc">normahub.cc</a>) · Open-Source Clean-Room Implementation (<code>Apache-2.0</code>) · Distributed <strong>AS-IS</strong>.</sub>
</p>

<p>
  <img src="https://img.shields.io/badge/Platforms-Linux%20%26%20Windows-18181B?style=flat-square" alt="Linux and Windows">
  <img src="https://img.shields.io/badge/Stack-Rust%20%C2%B7%20Tauri%20v2-18181B?style=flat-square" alt="Rust and Tauri v2">
  <img src="https://img.shields.io/badge/License-Apache--2.0-27272A?style=flat-square" alt="Apache-2.0 License">
  <img src="https://img.shields.io/badge/Implementation-Clean--Room-27272A?style=flat-square" alt="Clean-Room Implementation">
</p>

<p>
  <a href="https://github.com/Normahub/dictator-liberated/releases/download/v1.0.0/Dictator_1.0.0_x64-setup.exe"><img src="https://img.shields.io/badge/Download-Windows%20(.exe)-18181B?style=flat-square" alt="Download Windows (.exe)"></a>
  <a href="https://github.com/Normahub/dictator-liberated/releases/download/v1.0.0/Dictator_1.0.0_amd64.deb"><img src="https://img.shields.io/badge/Download-Linux%20(.deb)-18181B?style=flat-square" alt="Download Linux (.deb)"></a>
  <a href="https://github.com/Normahub/dictator-liberated/releases/download/v1.0.0/dictator-liberated-desktop-1.0.0-1.fc41.x86_64.rpm"><img src="https://img.shields.io/badge/Download-Linux%20(.rpm)-18181B?style=flat-square" alt="Download Linux (.rpm)"></a>
  <a href="https://github.com/Normahub/dictator-liberated/discussions/6"><img src="https://img.shields.io/badge/Feedback-Discussions%20%2F%20Setup%20Reports-27272A?style=flat-square" alt="Discussions / Setup Reports"></a>
  <a href="https://t.me/nhubcc"><img src="https://img.shields.io/badge/Telegram-%40nhubcc-27272A?style=flat-square" alt="Telegram (@nhubcc)"></a>
</p>

<p>
  <a href="#quick-install--verify">Install</a> ·
  <a href="#screenshots">Screenshots</a> ·
  <a href="#highlights">Highlights</a> ·
  <a href="#comparison">Comparison</a> ·
  <a href="#byom--host-mcp">BYOM &amp; MCP</a> ·
  <a href="#architecture--trust-model">Architecture</a> ·
  <a href="#build-from-source--development">Build</a> ·
  <a href="#faq">FAQ</a> ·
  <a href="#limitations--non-goals">Limitations</a> ·
  <a href="#security--privacy">Security</a> ·
  <a href="#license">License</a>
</p>

</div>

<div align="center">
  <img src="docs/assets/01-home.png" alt="Dictator Liberated — Home Dashboard, quick actions, VM status summary, and model selector (gpt-6.2-sol)" width="96%">
  <br>
  <sub><strong>Home Dashboard &amp; VM Status Summary</strong> — isolated Debian VM, local model selector (BYOM), plugins, and live desktop preview.</sub>
</div>

---

## Quick Install &amp; Verify

Pick the prebuilt installer for your OS ([all packages on GitHub Releases](https://github.com/Normahub/dictator-liberated/releases), including Arch `PKGBUILD` in `scripts/`):

| Platform | Package / Format | Direct Download |
| :--- | :--- | :--- |
| **Windows 10/11 (`x64`)** | NSIS Setup (recommended) · MSI | [Download `Dictator_1.0.0_x64-setup.exe`](https://github.com/Normahub/dictator-liberated/releases/download/v1.0.0/Dictator_1.0.0_x64-setup.exe) · [`MSI`](https://github.com/Normahub/dictator-liberated/releases/download/v1.0.0/Dictator_1.0.0_x64_en-US.msi) |
| **Ubuntu / Debian (`x86_64`)** | `.deb` package | [Download `Dictator_1.0.0_amd64.deb`](https://github.com/Normahub/dictator-liberated/releases/download/v1.0.0/Dictator_1.0.0_amd64.deb) |
| **Fedora / RHEL (`x86_64`)** | `.rpm` package | [Download `.rpm`](https://github.com/Normahub/dictator-liberated/releases/download/v1.0.0/dictator-liberated-desktop-1.0.0-1.fc41.x86_64.rpm) |
| **Integrity &amp; All Packages** | Checksums · Release archive | [`SHA256SUMS`](https://github.com/Normahub/dictator-liberated/releases/download/v1.0.0/SHA256SUMS) · [All Releases](https://github.com/Normahub/dictator-liberated/releases) |

<details>
<summary>Verify package checksums (SHA256SUMS) &amp; CLI install</summary>

```bash
# Linux — verify release package checksum
sha256sum -c SHA256SUMS --ignore-missing

# Ubuntu / Debian install
sudo apt install ./Dictator_*_amd64.deb
```

```powershell
# Windows (PowerShell) — verify release installer hash against SHA256SUMS
Get-FileHash .\Dictator_*_x64-setup.exe -Algorithm SHA256
```

</details>

### First Run (OOBE)

1. **Choose your model source (BYOM):** connect local models (`Ollama` / `LM Studio`), paste your own API key (`OpenAI`, `DeepSeek`, `Gemini`, `xAI`, `OpenRouter`, or any OpenAI-compatible URL), or sign in via 1-click OAuth with **Norma** (`normahub.cc`).
2. **Provision the isolated workspace:** onboarding downloads and initializes the dedicated Debian VM and installs local **Whisper** for offline dictation (after checking free disk space).
3. **Optional desktop environment:** the **XFCE + VNC** add-on is strictly opt-in and only downloaded if you enable it under **Plugins** or **Computer**.

> [!NOTE]
> Tried `v1.0.0` on Windows or Linux? Share a quick 1-line boot report (OS, virtualization mode, any friction) in [GitHub Discussions #6](https://github.com/Normahub/dictator-liberated/discussions/6), open an [Issue](https://github.com/Normahub/dictator-liberated/issues), or follow updates in [Telegram (@nhubcc)](https://t.me/nhubcc) — first-run feedback directly drives `v1.0.1`.

---

## Screenshots

<div align="center">
  <img src="docs/assets/02-chat.png" alt="Dictator Liberated — AI Chat Workspace with tool execution, code diff, and model bar (gpt-6.2-sol)" width="96%">
  <br>
  <sub><strong>AI Chat Workspace</strong> — VM tool execution log and inline code diff.</sub>
</div>

<br>

| **Onboarding (OOBE) — Telegram Setup** | **Telegram Bridge &amp; Account** |
| :---: | :---: |
| ![OOBE Telegram Setup](docs/assets/03-oobe-telegram.png) | ![Telegram Bridge](docs/assets/04-telegram.png) |

<br>

<div align="center">
  <img src="docs/assets/demo-voice-approvals.gif" alt="Dictator Liberated — system-wide overlays floating over the OS desktop: offline Whisper Voice HUD and live dictation playback" width="96%">
  <br>
  <sub><strong>System-Wide Offline Voice HUD</strong> — local <code>vm-whisper</code> push-to-talk overlay and direct text insertion into any active window.</sub>
</div>

---

## Highlights

<table>
  <tr>
    <td width="33%" valign="top">
      <h4>Isolated Linux VM + Live In-Chat VNC</h4>
      Runs <strong>Hermes Agent</strong> inside a dedicated Debian QEMU/KVM (or WHPX) virtual machine over VSOCK (<code>8642</code>). Enable the opt-in XFCE desktop add-on to watch or take over the agent's screen in a resizable <strong>live VNC split-pane</strong> beside Chat — with instant host-proxy <strong>Stop</strong> cancellation.
    </td>
    <td width="33%" valign="top">
      <h4>Zero-Secret Guest &amp; Host Policy Proxy</h4>
      LLM keys, OAuth tokens, and Telegram credentials stay on the host (OS Keychain / Secret Service / Windows Credential Manager) and never touch the VM disk. Agent traffic flows through a host SSRF-guarded proxy (<code>VSOCK 8080</code>) with streaming secret redaction and explicit human confirmation cards (<code>Enter</code> never approves).
    </td>
    <td width="33%" valign="top">
      <h4>Offline Dictation + Host MCP &amp; Telegram</h4>
      Strictly local <strong>Whisper</strong> speech-to-text with global push-to-talk HUD and zero cloud audio uploads. Includes a host-side <strong>MCP client</strong> (<code>Stdio</code> + <code>Streamable HTTP</code> + <code>OAuth 2.1</code>) and bidirectional <strong>Telegram</strong> control (BotFather + Grammers MTProto) with prompt-injection fencing.
    </td>
  </tr>
</table>

---

## Comparison

| Feature | **Dictator Liberated** | **Telegram (macOS)** | **Docker Ports** |
| :--- | :--- | :--- | :--- |
| **License &amp; Code** | **Apache-2.0** (clean-room Rust/Tauri) | MIT (official repo) | Community forks |
| **Platforms** | **Linux** (`.deb`, `.rpm`, Arch) &amp; **Windows** (`x64`) | macOS 14+ Apple Silicon | Win/macOS via Docker |
| **Host Runtime** | **Native Rust + Tauri v2** (on-demand VM) | Native Swift app | Docker Desktop daemon |
| **Isolation** | **QEMU/KVM or WHPX** + `vsock` + SSRF proxy | Apple Virtualization | Shared-kernel container |
| **Live GUI / VNC** | **Opt-in XFCE + in-chat RFB/VNC pane** | Native macOS UI | Headless / terminal |
| **Voice Input** | **100% offline Whisper** | macOS dictation | External / none |
| **Host MCP** | **Stdio + Streamable HTTP + OAuth 2.1 (5 presets)** | Built-in app tools | Manual host scripts |
| **Models (BYOM)** | **Ollama / LM Studio, any API key, Norma** | Built-in providers | Env configuration |

---

## BYOM &amp; Host MCP

### Zero Vendor Lock-In (BYOM)

Dictator works cleanly with three independent model tracks:

1. **100% Local (Offline):** `Ollama Local` and `LM Studio` — zero cloud dependencies or token bills.
2. **Bring Your Own Key (BYOK):** direct API keys for `OpenAI`, `DeepSeek`, `Gemini`, `xAI`, `OpenRouter`, `Ollama Cloud`, or any **Custom OpenAI-compatible endpoint**.
3. **Optional Managed Gateway (`Norma`):** 1-click `OAuth 2.0 PKCE` login via [normahub.cc](https://normahub.cc) (`client_id = dictator-liberated-desktop`) for users who want unified model access without setting up separate accounts.

### Host MCP Client &amp; Curated Presets

The host runtime (`crates/core/src/mcp_client.rs` and `mcp_oauth.rs`) connects up to `20` external MCP servers over **Stdio** (`2024-11-05`, sanitizing 31 loader/proxy env variables and 17 env prefixes) or **Streamable HTTP** (`2025-06-18`, with `OAuth 2.1 PKCE` and SSRF checks), and ships with `5` built-in curated presets:

- **Desktop UI Automation** (`agent-desktop mcp` · `Stdio`)
- **Workspace Filesystem** (`npx -y @modelcontextprotocol/server-filesystem` · `Stdio`)
- **GitHub** (`https://api.githubcopilot.com/mcp/` · `Streamable HTTP`)
- **Context7 Docs** (`https://mcp.context7.com/mcp` · `Streamable HTTP`)
- **Figma Desktop** (`http://localhost:3845/mcp` · `Streamable HTTP`)

---

## Architecture &amp; Trust Model

```mermaid
flowchart TB
  subgraph Host["Host Desktop App (Rust + Tauri v2 + React 19)"]
    STT["Offline STT<br/>Whisper"]
    UI["Chat UI + Live VNC<br/>+ Approval Overlay"]
    Vault["OS Secret Vault<br/>Secret Service / CredMan"]
    TG["Telegram Bridge<br/>BotFather + MTProto"]
    Proxy["HostHttpProxy<br/>SSRF Guard + Scrubber"]
    MCP["Host MCP Client<br/>Stdio / HTTP / OAuth 2.1"]
  end

  subgraph Guest["Isolated Debian VM (QEMU/KVM or WHPX)"]
    Hermes["Hermes Agent<br/>127.0.0.1:8642"]
    Tools["Guest Terminal +<br/>Sandboxed Workspace"]
    XFCE["Opt-In XFCE<br/>+ x11vnc"]
  end

  LLM["External LLM APIs,<br/>Norma, or Local Ollama"]

  STT -->|"Offline voice"| UI
  UI -->|"VSOCK 8642"| Hermes
  UI <-->|"RFB 3.8 VNC"| XFCE
  Hermes --> Tools
  Hermes -->|"VSOCK 8080"| Proxy
  Hermes -->|"Host MCP"| MCP
  Vault -.->|"Host-only keys"| Proxy
  TG <-->|"Approval Lock"| Proxy
  Proxy -->|"HTTPS (SSRF)"| LLM
```

<details>
<summary><strong>Workspace Structure</strong></summary>

| Path | Role |
| :--- | :--- |
| `crates/core` | VM lifecycle &amp; cloud-init provisioning, `HostHttpProxy`, SSRF guard, secret scrubber, Host MCP client (`mcp_client.rs` / `mcp_oauth.rs`), approval lock, memory store, diagnostics exporter, GitHub Releases updater |
| `crates/platform-common` | Shared platform traits (HTTP client, secret vault, VSOCK, audio, tray, updater) |
| `crates/platform-linux` | Linux Secret Service, Wayland/X11 hotkey/HUD/clipboard, PipeWire/PulseAudio, KVM/VSOCK |
| `crates/platform-windows` | Windows Credential Manager, Win32 tray/dialogs, QEMU WHPX/SLIRP transport |
| `crates/telegram` | BotFather &amp; Grammers MTProto transport, confirmation cards, chunking |
| `crates/cli` &amp; `crates/setup-helper` | CLI utilities and setup helpers |
| `apps/desktop` | React 19 + TypeScript + Vite frontend (Chat, zero-dep RFB 3.8 VNC client, OOBE, Settings) and Tauri v2 Rust backend (`apps/desktop/src-tauri`) |
| `packages/design-tokens` | Shared UI design tokens |
| `packages/i18n` | Localization catalog and RTL/plural helpers (`en`, `ru`, `uk`, `es`, `it`, `fa`) |
| [`docs/UI_FUNCTIONAL_WIREFRAME.html`](docs/UI_FUNCTIONAL_WIREFRAME.html) | Clean-room standalone HTML functional wireframe prototype |

</details>

<details>
<summary><strong>Key Security Invariants</strong></summary>

- **Zero secrets in guest VM:** API keys and OAuth/Telegram tokens are never written to the VM disk; `HostHttpProxy` injects credentials host-side and scrubs secrets from both buffered and SSE streaming responses.
- **Single-winner approval lock:** interactive confirmation cards enforce that `Return`/`Enter` **never** approves and `Escape` always declines; remembered `AlwaysApprove` / `NeverAllow` rules are persisted and revocable in Settings.
- **Instant Stop cancellation:** clicking Stop in Chat drops the VSOCK stream, aborts in-flight upstream LLM calls in `HostHttpProxy`, blocks trailing tool/MCP/web calls for the cancelled turn, and auto-declines pending approval popups.
- **Host script broker &amp; sanitized diagnostics:** host scripts obey `host_scripts_policy.json` (`Allow` / `Confirm` / `Deny`); the built-in diagnostics exporter (`crates/core/src/diagnostics.rs`) strips secrets, chats, prompts, IPs, and home usernames.

</details>

---

## Clean-Room Provenance

**Dictator Liberated** is an **independent clean-room implementation** inspired by the public product concept of [TelegramMessenger/Dictator](https://github.com/TelegramMessenger/Dictator) (MIT, macOS-only), written from scratch for **Linux and Windows**.

- **Zero borrowed proprietary assets:** no binaries were decompiled or reverse-engineered, and no proprietary source code or trademarked icons were copied.
- **Public design provenance:** [`docs/UI_FUNCTIONAL_WIREFRAME.html`](docs/UI_FUNCTIONAL_WIREFRAME.html) is preserved in the repository as the standalone clean-room wireframe prototype used to implement the desktop UI and user flows.
- **No affiliation:** independent project maintained by **Norma** contributors; not affiliated with, endorsed by, or sponsored by Telegram FZ-LLC or Telegram Messenger Inc.

---

## Build from Source &amp; Development

Prerequisites: **Rust 1.89+**, **Node.js 22+**, **pnpm 10+**, and **QEMU/KVM** (Linux) or **QEMU + WebView2** (Windows).

<details>
<summary><strong>Ubuntu / Debian (.deb)</strong></summary>

```bash
pnpm install
bash scripts/build-ubuntu-deb.sh
# Equivalent:
pnpm build:deb
```

</details>

<details>
<summary><strong>Arch Linux</strong></summary>

```bash
pnpm install
bash scripts/build-arch-pkg.sh
# Or unbundled release binary:
pnpm --filter @dictator-liberated/desktop tauri build --no-bundle
```

</details>

<details>
<summary><strong>Fedora / RHEL (.rpm)</strong></summary>

```bash
pnpm install
bash scripts/build-rpm.sh
```

</details>

<details>
<summary><strong>Windows (x64 .exe / .msi)</strong></summary>

```powershell
pnpm install
powershell -ExecutionPolicy Bypass -File scripts/build-windows.ps1
```

</details>

<details>
<summary><strong>Development &amp; Tests</strong></summary>

```bash
# Mock UI preview in browser (no VM required):
pnpm dev:mock

# Rust workspace tests:
cargo test --workspace

# Frontend unit tests & production bundle check:
pnpm --filter @dictator-liberated/desktop test
pnpm --filter @dictator-liberated/desktop build
```

</details>

---

## FAQ

<details open>
<summary><strong>Does Telegram Dictator work on Linux or Windows?</strong></summary>

The upstream `TelegramMessenger/Dictator` repository targets macOS 14+ on Apple Silicon via `Virtualization.framework`. **Dictator Liberated** is an independent clean-room implementation built specifically for **Linux (`.deb`, `.rpm`, Arch · Wayland/X11)** and **Windows (`x64`)** using hardware-isolated QEMU/KVM and WHPX virtual machines.

</details>

<details>
<summary><strong>Can Dictator Liberated run 100% offline without cloud APIs?</strong></summary>

Yes. Pair local **Ollama** or **LM Studio** endpoints with the built-in offline **Whisper** speech-to-text engine inside the local Debian VM. Prompts, files, and microphone audio remain entirely on your machine.

</details>

<details>
<summary><strong>Why use a QEMU/KVM VM instead of Docker Desktop?</strong></summary>

QEMU/KVM (`WHPX` on Windows) isolates agent command execution at the hypervisor kernel boundary rather than sharing the host kernel via containers, and launches directly from the Rust/Tauri v2 host binary without requiring a background Docker Desktop daemon or paid Docker subscription.

</details>

<details>
<summary><strong>Can the AI agent inside the VM read my API keys or Telegram session?</strong></summary>

No. LLM API keys, OAuth tokens, and Telegram BotFather/MTProto credentials are stored strictly on the host OS credential vault (Secret Service / Windows Credential Manager). `HostHttpProxy` injects upstream headers host-side over `VSOCK 8080` and scrubs secret patterns from buffered and SSE responses before forwarding to the VM.

</details>

<details>
<summary><strong>Is Dictator Liberated affiliated with Telegram?</strong></summary>

No. Dictator Liberated is an independent clean-room open-source project (`Apache-2.0`) maintained by Norma contributors. It is not affiliated with, endorsed by, or sponsored by Telegram FZ-LLC or Telegram Messenger Inc.

</details>

---

## Limitations &amp; Non-Goals

- **AI-assisted codebase, distributed `AS-IS`:** core architecture and components were authored via AI-assisted engineering; inspect the code and test in your environment before granting sensitive permissions.
- **Linux &amp; Windows only:** macOS is out of scope because Apple Silicon macOS already has the first-party MIT-licensed `TelegramMessenger/Dictator`.
- **Virtualization &amp; disk footprint:** requires hardware virtualization (`KVM` on Linux or `WHPX`/`Hyper-V` on Windows; software `QEMU TCG` works as a slower fallback) and several GB of free disk space for the Debian VM image and Whisper weights.
- **Opt-in GUI inside the VM:** XFCE + VNC is not preinstalled and downloads only when explicitly enabled.
- **Release binaries without EV code signing:** prebuilt installers are not signed with commercial EV certificates — verify `SHA256SUMS` or build directly from source.
- **Defense-in-depth, not magic:** SSRF guards, secret scrubbing, and prompt-injection fencing reduce risk, but enabling `Always Approve`, read-write shared host folders, or full Telegram account access grants real capabilities to the agent.

---

## Security &amp; Privacy

- **Zero telemetry:** Dictator Liberated collects no analytics or crash telemetry; microphone audio stays offline (`Whisper`), and keys remain in your OS Secret Vault (see [`PRIVACY.md`](PRIVACY.md)).
- **Vulnerability reporting:** do **not** open public GitHub issues for security vulnerabilities — use [GitHub Security Advisories](https://github.com/Normahub/dictator-liberated/security/advisories) or email **`security@normahub.cc`** (see [`SECURITY.md`](.github/SECURITY.md)).

---

## License

Licensed under the **Apache License 2.0** (`Copyright 2026 Norma Contributors (Dictator Liberated)` — maintained independently by individual contributors without a commercial legal entity). See [`LICENSE`](LICENSE), [`NOTICE`](NOTICE), and [`THIRD_PARTY_LICENSES.md`](THIRD_PARTY_LICENSES.md). QEMU/OVMF runtime distribution follows standard *mere aggregation* terms (`GPLv2`).

Contributions are welcome under [`CONTRIBUTING.md`](.github/CONTRIBUTING.md) and [`CODE_OF_CONDUCT.md`](.github/CODE_OF_CONDUCT.md).

<div align="center">
  <br>
  <sub>Maintained by <strong>Norma</strong> Contributors (<a href="https://normahub.cc">normahub.cc</a>) · <code>Apache-2.0</code> · Distributed <strong>AS-IS</strong></sub>
</div>
