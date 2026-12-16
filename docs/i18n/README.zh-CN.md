<div align="center">

<h1>Dictator Liberated</h1>

[English](../../README.md) · **简体中文** · [Русский](README.ru.md) · [日本語](README.ja.md)

<p>
  <strong>面向 Linux 与 Windows 的开源净室（Clean-Room）桌面 AI Agent，基于 Rust 与 Tauri v2 构建：硬件隔离的 QEMU/KVM &amp; WHPX Linux 虚拟机、零密钥宿主机代理、聊天窗口内实时 VNC、100% 离线 Whisper 语音听写、Host MCP 客户端、Telegram 双向控制以及 BYOM（支持 Ollama、LM Studio 及任意 OpenAI 兼容接口）。</strong>
  <br>
  <sub>由 <strong>Norma</strong> 社区开发者维护（<a href="https://normahub.cc">normahub.cc</a>）· 开源净室实现（<code>Apache-2.0</code>）· 按 <strong>「现状」（AS-IS）</strong> 分发。</sub>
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
  <a href="https://github.com/Normahub/dictator-liberated/discussions/6"><img src="https://img.shields.io/badge/Feedback-Discussions%20%236-27272A?style=flat-square" alt="Discussions #6"></a>
  <a href="https://t.me/nhubcc"><img src="https://img.shields.io/badge/Telegram-%40nhubcc-27272A?style=flat-square" alt="Telegram (@nhubcc)"></a>
</p>

<p>
  <a href="#快速安装与验证">安装</a> ·
  <a href="#界面截图">截图</a> ·
  <a href="#核心特性">特性</a> ·
  <a href="#方案对比">对比</a> ·
  <a href="#byom-与-host-mcp">BYOM 与 MCP</a> ·
  <a href="#架构与信任模型">架构</a> ·
  <a href="#从源码构建与开发">编译</a> ·
  <a href="#常见问题-faq">FAQ</a> ·
  <a href="#已知限制与非目标">限制</a> ·
  <a href="#安全与隐私">安全</a> ·
  <a href="#开源协议">协议</a>
</p>

</div>

<div align="center">
  <img src="../assets/01-home.png" alt="Dictator Liberated — 主面板、虚拟机状态摘要与模型选择（gpt-6.2-sol）" width="96%">
  <br>
  <sub><strong>主面板与状态摘要</strong> — 独立 Debian 虚拟机、本地/BYOM 模型选择、插件管理与实时桌面预览。</sub>
</div>

---

## 快速安装与验证

选择对应系统的预编译安装包（[所有发布包见 GitHub Releases](https://github.com/Normahub/dictator-liberated/releases)，Arch `PKGBUILD` 位于 `scripts/`）：

| 平台 | 安装包格式 | 直接下载 |
| :--- | :--- | :--- |
| **Windows 10/11 (`x64`)** | NSIS 安装包（推荐） · MSI | [下载 `Dictator_1.0.0_x64-setup.exe`](https://github.com/Normahub/dictator-liberated/releases/download/v1.0.0/Dictator_1.0.0_x64-setup.exe) · [`MSI`](https://github.com/Normahub/dictator-liberated/releases/download/v1.0.0/Dictator_1.0.0_x64_en-US.msi) |
| **Ubuntu / Debian (`x86_64`)** | `.deb` 安装包 | [下载 `Dictator_1.0.0_amd64.deb`](https://github.com/Normahub/dictator-liberated/releases/download/v1.0.0/Dictator_1.0.0_amd64.deb) |
| **Fedora / RHEL (`x86_64`)** | `.rpm` 安装包 | [下载 `.rpm`](https://github.com/Normahub/dictator-liberated/releases/download/v1.0.0/dictator-liberated-desktop-1.0.0-1.fc41.x86_64.rpm) |
| **校验与全部版本** | 校验和 · 历史版本 | [`SHA256SUMS`](https://github.com/Normahub/dictator-liberated/releases/download/v1.0.0/SHA256SUMS) · [All Releases](https://github.com/Normahub/dictator-liberated/releases) |

<details>
<summary>校验安装包哈希值（SHA256SUMS）与命令行安装</summary>

```bash
# Linux — 校验安装包哈希值
sha256sum -c SHA256SUMS --ignore-missing

# Ubuntu / Debian 安装
sudo apt install ./Dictator_*_amd64.deb
```

```powershell
# Windows (PowerShell) — 核对安装包哈希与 SHA256SUMS
Get-FileHash .\Dictator_*_x64-setup.exe -Algorithm SHA256
```

</details>

### 首次运行（OOBE）

1. **选择模型来源（BYOM）：** 连接本地模型（`Ollama` / `LM Studio`）、填写自有 API Key（`OpenAI`、`DeepSeek`、`Gemini`、`xAI`、`OpenRouter` 或任意 OpenAI 兼容端点），或通过 **Norma**（`normahub.cc`）一键 OAuth 登录。
2. **初始化隔离工作区：** 引导向导在检查可用磁盘空间后，将下载并初始化独立 Debian 虚拟机及本地离线 **Whisper** 语音模型。
3. **按需启用图形桌面：** **XFCE + VNC** 环境严格采用按需下载（opt-in），仅在用户在 **Plugins** 或 **Computer** 页面主动开启后安装。

> [!NOTE]
> 在 Windows 或 Linux 上试用过 `v1.0.0` 吗？欢迎在 [GitHub Discussions #6](https://github.com/Normahub/dictator-liberated/discussions/6) 提交简短启动反馈（系统版本、虚拟化模式或遇到的问题），或提交 [Issue](https://github.com/Normahub/dictator-liberated/issues) —— 你的反馈将直接用于确定 `v1.0.1` 的修复优先级。

---

## 界面截图

<div align="center">
  <img src="../assets/02-chat.png" alt="Dictator Liberated — AI 对话工作区，展示虚拟机工具执行日志与代码 Diff（gpt-6.2-sol）" width="96%">
  <br>
  <sub><strong>AI 对话工作区</strong> — 虚拟机工具调用记录与内联代码 Diff 预览。</sub>
</div>

<br>

| **首次引导（OOBE）— Telegram 配置** | **Telegram 桥接与账号管理** |
| :---: | :---: |
| ![OOBE Telegram Setup](../assets/03-oobe-telegram.png) | ![Telegram Bridge](../assets/04-telegram.png) |

<br>

<div align="center">
  <img src="../assets/demo-voice-approvals.gif" alt="Dictator Liberated — 全局桌面悬浮层：离线 Whisper 语音 HUD 与实时听写上屏" width="96%">
  <br>
  <sub><strong>全局离线语音 HUD 悬浮层</strong> — 本地 <code>vm-whisper</code> 离线听写并直接输入到任意活动窗口。</sub>
</div>

---

## 核心特性

<table>
  <tr>
    <td width="33%" valign="top">
      <h4>硬件隔离 Linux 虚拟机 + 聊天内实时 VNC</h4>
      在基于 QEMU/KVM（Windows 为 WHPX）的独立 Debian 虚拟机内运行 <strong>Hermes Agent</strong>，通过 <code>VSOCK 8642</code> 通信。开启可选 XFCE 桌面后，可在聊天右侧分栏实时观看或接管 Agent 屏幕，并支持宿主机代理即时 <strong>Stop</strong> 中断。
    </td>
    <td width="33%" valign="top">
      <h4>虚拟机零密钥 + 宿主机策略代理</h4>
      LLM 密钥、OAuth 令牌与 Telegram 会话仅保存在宿主机系统凭据库（Secret Service / Windows Credential Manager），绝不写入虚拟机磁盘。出站流量经宿主机带 SSRF 防护的代理（<code>VSOCK 8080</code>）转发，流式脱敏，高危操作需人工点击确认（<code>Enter</code> 键绝不触发批准）。
    </td>
    <td width="33%" valign="top">
      <h4>离线语音听写 + Host MCP 与 Telegram</h4>
      内置纯本地 <strong>Whisper</strong> 语音识别与全局悬浮 HUD，音频绝不上传云端。宿主机原生集成 <strong>MCP 客户端</strong>（<code>Stdio</code> + <code>Streamable HTTP</code> + <code>OAuth 2.1</code>）与双向 <strong>Telegram</strong> 控制（BotFather + Grammers MTProto），附带外部输入提示词注入隔离。
    </td>
  </tr>
</table>

---

## 方案对比

| 维度 | **Dictator Liberated** | **Telegram (macOS)** | **Docker 社区移植版** |
| :--- | :--- | :--- | :--- |
| **协议与实现** | **Apache-2.0**（Rust/Tauri 净室重写） | MIT（官方仓库） | 社区衍生分支 |
| **支持平台** | **Linux**（`.deb` / `.rpm` / Arch）与 **Windows**（`x64`） | 仅 macOS 14+ Apple Silicon | 通过 Docker 运行 |
| **宿主机运行时** | **原生 Rust + Tauri v2**（按需启动虚拟机） | 原生 Swift 应用 | 需常驻 Docker Desktop |
| **沙箱隔离** | **QEMU/KVM 或 WHPX** + `vsock` + SSRF 代理 | Apple Virtualization | 共享内核容器 |
| **图形与 VNC** | **按需 XFCE + 聊天内实时 VNC 分栏** | macOS 原生界面 | 终端 / 无头容器 |
| **语音听写** | **100% 离线 Whisper** | macOS 内置听写 | 外接方案 / 无 |
| **Host MCP** | **Stdio + Streamable HTTP + OAuth 2.1（5 个预设）** | 原生应用工具 | 宿主机手动脚本 |
| **模型接入** | **BYOM：Ollama / LM Studio、自有密钥、Norma** | 内置模型配置 | 环境变量配置 |

---

## BYOM 与 Host MCP

### 无供应商锁定（BYOM）

Dictator 原生支持三条互不绑定的模型接入路径：

1. **100% 本地离线：** `Ollama Local` 与 `LM Studio`，推理请求与数据完全不出本机。
2. **自带密钥（BYOK）：** 直连 `OpenAI`、`DeepSeek`、`Gemini`、`xAI`、`OpenRouter`、`Ollama Cloud` 或任意 **自定义 OpenAI 兼容接口 URL**。
3. **可选托管网关（`Norma`）：** 通过 [normahub.cc](https://normahub.cc) 进行一键 `OAuth 2.0 PKCE` 登录（`client_id = dictator-liberated-desktop`），适合希望免折腾多个上游账号的用户。

### Host MCP 客户端与内置预设

宿主机运行时（`crates/core/src/mcp_client.rs` 与 `mcp_oauth.rs`）支持同时连接最多 `20` 个外部 MCP 服务，涵盖 **Stdio**（`2024-11-05`，启动子进程时清理 `31` 个敏感加载器/代理环境变量及 `17` 个环境变量前缀）与 **Streamable HTTP**（`2025-06-18`，支持 `OAuth 2.1 PKCE` 与 SSRF 校验），内置 `5` 个常用预设：

- **Desktop UI Automation** (`agent-desktop mcp` · `Stdio`)
- **Workspace Filesystem** (`npx -y @modelcontextprotocol/server-filesystem` · `Stdio`)
- **GitHub** (`https://api.githubcopilot.com/mcp/` · `Streamable HTTP`)
- **Context7 Docs** (`https://mcp.context7.com/mcp` · `Streamable HTTP`)
- **Figma Desktop** (`http://localhost:3845/mcp` · `Streamable HTTP`)

---

## 架构与信任模型

```mermaid
flowchart TB
  subgraph Host["宿主机桌面端 (Rust + Tauri v2 + React 19)"]
    STT["本地离线语音<br/>Whisper"]
    UI["AI 对话 + 实时 VNC<br/>+ 确认弹窗"]
    Vault["系统凭据库<br/>Secret Service / CredMan"]
    TG["Telegram 桥接<br/>BotFather + MTProto"]
    Proxy["HostHttpProxy<br/>SSRF 防护 + 密钥脱敏"]
    MCP["Host MCP 客户端<br/>Stdio / HTTP / OAuth 2.1"]
  end

  subgraph Guest["独立隔离 Debian 虚拟机 (QEMU/KVM 或 WHPX)"]
    Hermes["Hermes Agent<br/>127.0.0.1:8642"]
    Tools["虚拟机终端与<br/>隔离工作区"]
    XFCE["按需安装 XFCE<br/>+ x11vnc"]
  end

  LLM["外部 LLM API / Norma<br/>或本地 Ollama"]

  STT -->|"离线听写"| UI
  UI -->|"VSOCK 8642"| Hermes
  UI <-->|"RFB 3.8 VNC"| XFCE
  Hermes --> Tools
  Hermes -->|"VSOCK 8080"| Proxy
  Hermes -->|"Host MCP"| MCP
  Vault -.->|"仅宿主机注入密钥"| Proxy
  TG <-->|"单选确认锁"| Proxy
  Proxy -->|"HTTPS (SSRF)"| LLM
```

<details>
<summary><strong>工作区目录结构</strong></summary>

| 路径 | 职责说明 |
| :--- | :--- |
| `crates/core` | 虚拟机生命周期与 `cloud-init` 初始化、`HostHttpProxy`、SSRF 防护、密钥脱敏器、Host MCP 客户端（`mcp_client.rs` / `mcp_oauth.rs`）、确认锁、记忆存储、脱敏诊断导出、GitHub Releases 更新检查 |
| `crates/platform-common` | 跨平台抽象 Trait（HTTP 客户端、凭据库、VSOCK、音频、托盘、更新器） |
| `crates/platform-linux` | Linux Secret Service、Wayland/X11 热键/HUD/剪贴板、PipeWire/PulseAudio、KVM/VSOCK |
| `crates/platform-windows` | Windows Credential Manager、Win32 系统托盘与弹窗、QEMU WHPX/SLIRP 传输 |
| `crates/telegram` | BotFather 与 Grammers MTProto 通信、交互确认卡片、消息分块 |
| `crates/cli` 与 `crates/setup-helper` | CLI 工具与环境安装辅助程序 |
| `apps/desktop` | React 19 + TypeScript + Vite 前端（对话界面、零依赖 RFB 3.8 VNC 客户端、OOBE、设置）及 Tauri v2 Rust 后端（`apps/desktop/src-tauri`） |
| `packages/design-tokens` | 共享 UI 设计变量 |
| `packages/i18n` | 多语言词条与 RTL/复数规则助手（`en`、`ru`、`uk`、`es`、`it`、`fa`） |
| [`docs/UI_FUNCTIONAL_WIREFRAME.html`](../UI_FUNCTIONAL_WIREFRAME.html) | 独立 HTML 功能线框原型（净室设计来源记录） |

</details>

<details>
<summary><strong>核心安全不变量</strong></summary>

- **虚拟机零密钥：** API Key 与 OAuth/Telegram 令牌绝不落地虚拟机磁盘；`HostHttpProxy` 仅在宿主机注入认证头，并在缓冲与 SSE 流式响应中清洗泄露的密钥模式。
- **单选严格确认锁：** 交互式确认弹窗强制设定 `Return`/`Enter` **永不批准**、`Escape` 一律拒绝；已记忆的 `AlwaysApprove` / `NeverAllow` 规则持久化保存，且随时可在设置中撤销。
- **即时 Stop 中断：** 点击聊天中的 Stop 会断开 VSOCK 流、立即中止 `HostHttpProxy` 正在进行的 LLM 上游请求、拦截该轮次后续拖尾的工具/MCP/网络调用，并自动拒绝待处理的确认弹窗。
- **宿主机脚本策略与脱敏诊断：** 宿主机脚本受 `host_scripts_policy.json`（`Allow` / `Confirm` / `Deny`）约束；内置诊断导出器（`crates/core/src/diagnostics.rs`）自动剥离密钥、聊天内容、提示词、IP 及本地用户名。

</details>

---

## 净室开发声明（Clean-Room Provenance）

**Dictator Liberated** 是受公开的 [TelegramMessenger/Dictator](https://github.com/TelegramMessenger/Dictator)（MIT 协议，仅限 macOS）产品概念启发，针对 **Linux 与 Windows** 从零独立编写的 **净室（Clean-Room）开源实现**。

- **零借用闭源资产：** 未对任何闭源二进制文件执行反编译或逆向工程，未复制任何专有源码或受商标保护的图标资源。
- **公开设计溯源：** 仓库中保留了独立编写的纯前端功能线框原型 [`docs/UI_FUNCTIONAL_WIREFRAME.html`](../UI_FUNCTIONAL_WIREFRAME.html)，作为界面与交互逻辑的独立设计依据。
- **无官方关联声明：** 本项目由 **Norma** 独立开发者社区维护，与 Telegram FZ-LLC 及 Telegram Messenger Inc. 无任何隶属、赞助或官方背书关系。

---

## 从源码构建与开发

环境要求：**Rust 1.89+**、**Node.js 22+**、**pnpm 10+**，以及 **QEMU/KVM**（Linux）或 **QEMU + WebView2**（Windows）。

<details>
<summary><strong>Ubuntu / Debian (.deb)</strong></summary>

```bash
pnpm install
bash scripts/build-ubuntu-deb.sh
# 或等效命令：
pnpm build:deb
```

</details>

<details>
<summary><strong>Arch Linux</strong></summary>

```bash
pnpm install
bash scripts/build-arch-pkg.sh
# 或仅编译可执行文件：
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
<summary><strong>本地调试与测试</strong></summary>

```bash
# 在浏览器中基于 Mock 数据预览 UI（无需启动虚拟机）：
pnpm dev:mock

# Rust 工作区单元测试：
cargo test --workspace

# 前端单元测试与生产包构建校验：
pnpm --filter @dictator-liberated/desktop test
pnpm --filter @dictator-liberated/desktop build
```

</details>

---

## 常见问题 (FAQ)

<details open>
<summary><strong>Telegram Dictator 支持 Linux 或 Windows 吗？</strong></summary>

官方的 `TelegramMessenger/Dictator` 仅面向搭载 Apple Silicon 的 macOS 14+（依赖 `Virtualization.framework`）。**Dictator Liberated** 是专为 **Linux（`.deb`、`.rpm`、Arch · Wayland/X11）** 和 **Windows（`x64`）** 从零开发的独立净室实现，采用硬件级 QEMU/KVM 与 WHPX 虚拟机隔离。

</details>

<details>
<summary><strong>能否完全离线运行，不连接任何云端 API？</strong></summary>

可以。将模型接入切换为本地 **Ollama** 或 **LM Studio**，并配合内置 Debian 虚拟机中的离线 **Whisper** 语音识别引擎，所有提示词、文件操作与语音音频均完全保留在本地设备。

</details>

<details>
<summary><strong>为什么选择 QEMU/KVM 虚拟机而不是 Docker Desktop？</strong></summary>

QEMU/KVM（Windows 下为 WHPX）在硬件虚拟化与独立 Linux 内核边界上隔离 Agent 命令，避免容器方案与宿主机共享内核；同时由 Rust/Tauri v2 宿主机二进制直接拉起，无需安装或后台常驻 Docker Desktop。

</details>

<details>
<summary><strong>虚拟机内的 AI Agent 能读取我的 API 密钥或 Telegram 会话吗？</strong></summary>

不能。所有 LLM API Key、OAuth 令牌及 Telegram BotFather/MTProto 会话均严格加密存储在宿主机系统凭据库中。`HostHttpProxy` 仅在宿主机侧通过 `VSOCK 8080` 注入请求头，并在返回给虚拟机前清洗响应正文与 SSE 流中的密钥模式。

</details>

<details>
<summary><strong>Dictator Liberated 与 Telegram 官方有关联吗？</strong></summary>

没有任何关联。本项目是独立开源项目（`Apache-2.0`），由 Norma 社区独立贡献者维护，未经 Telegram FZ-LLC 或 Telegram Messenger Inc. 授权、赞助或背书。

</details>

---

## 已知限制与非目标

- **AI 辅助编码，按 `AS-IS` 分发：** 核心架构与代码大量借助 AI 辅助工程编写；在授予敏感宿主机目录或外部账号权限前，请先审阅源码并在可控环境中验证。
- **仅限 Linux 与 Windows：** 暂不支持 macOS，因 Apple Silicon macOS 已有官方开源的 `TelegramMessenger/Dictator`（MIT）。
- **虚拟化与磁盘空间需求：** 流畅运行需要硬件虚拟化支持（Linux `KVM` 或 Windows `WHPX`/`Hyper-V`；纯软件 `QEMU TCG` 性能较低），以及数 GB 可用磁盘空间用于存放 Debian 镜像与 Whisper 权重。
- **可选虚拟机桌面：** XFCE + VNC 不会预装，仅在用户手动触发时下载。
- **暂未购买商业 EV 代码签名证书：** 预编译安装包未附带昂贵的 EV 签名，请在运行前校验 `SHA256SUMS` 或直接从源码编译。
- **纵深防御并非万能：** SSRF 校验、密钥脱敏与提示词注入隔离可降低风险，但启用 `Always Approve`、读写挂载宿主机文件夹或接入个人 Telegram 会话仍会赋予 Agent 实际执行权限。

---

## 安全与隐私

- **零遥测：** Dictator Liberated 不收集使用分析或后台崩溃遥测；麦克风音频全部本地识别（`Whisper`），密钥仅留存在宿主机系统凭据库中（详见 [`PRIVACY.md`](../../PRIVACY.md)）。
- **漏洞披露：** 请**勿**在公开 GitHub Issues 中披露安全漏洞 — 请通过 [GitHub Security Advisories](https://github.com/Normahub/dictator-liberated/security/advisories) 或发送邮件至 **`security@normahub.cc`** 报告（详见 [`SECURITY.md`](../../.github/SECURITY.md)）。

---

## 开源协议

基于 **Apache License 2.0** 开源（`Copyright 2026 Norma Contributors (Dictator Liberated)` — 由独立自然人开发者共同维护，非商业法人实体）。详情请参阅 [`LICENSE`](../../LICENSE)、[`NOTICE`](../../NOTICE) 与 [`THIRD_PARTY_LICENSES.md`](../../THIRD_PARTY_LICENSES.md)。QEMU/OVMF 运行时组件依据 *mere aggregation* 原则（`GPLv2`）独立分发。

欢迎按照 [`CONTRIBUTING.md`](../../.github/CONTRIBUTING.md) 与 [`CODE_OF_CONDUCT.md`](../../.github/CODE_OF_CONDUCT.md) 提交贡献与 Pull Request。

<div align="center">
  <br>
  <sub>由 <strong>Norma</strong> 社区贡献者维护（<a href="https://normahub.cc">normahub.cc</a>）· <code>Apache-2.0</code> · 按 <strong>AS-IS</strong> 分发</sub>
</div>
