<div align="center">

<h1>Dictator Liberated</h1>

[English](../../README.md) · [简体中文](README.zh-CN.md) · [Русский](README.ru.md) · **日本語**

<p>
  <strong>Linux・Windows 向けのクリーンルーム実装オープンソース デスクトップ AI エージェント（Rust + Tauri v2）：QEMU/KVM・WHPX による隔離 Linux VM、ゼロシークレット ホストプロキシ、チャット内ライブ VNC、100% オフライン Whisper 音声入力、Host MCP、Telegram ブリッジ、BYOM（Ollama / LM Studio / 任意の OpenAI 互換 API）に対応。</strong>
  <br>
  <sub>Maintained by <strong>Norma</strong> contributors (<a href="https://normahub.cc">normahub.cc</a>) · Open-Source Clean-Room Implementation (<code>Apache-2.0</code>) · Distributed <strong>AS-IS</strong>.</sub>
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
  <a href="#クイックインストールと検証">インストール</a> ·
  <a href="#スクリーンショット">スクリーンショット</a> ·
  <a href="#主な機能">機能</a> ·
  <a href="#比較">比較</a> ·
  <a href="#byom-と-host-mcp">BYOM / MCP</a> ·
  <a href="#アーキテクチャと信頼モデル">設計</a> ·
  <a href="#ソースからのビルドと開発">ビルド</a> ·
  <a href="#よくある質問-faq">FAQ</a> ·
  <a href="#制限事項と非目標">制限事項</a> ·
  <a href="#セキュリティとプライバシー">セキュリティ</a> ·
  <a href="#ライセンス">ライセンス</a>
</p>

</div>

<div align="center">
  <img src="../assets/01-home.png" alt="Dictator Liberated — ホームダッシュボード、VM ステータス概要、モデル選択（gpt-6.2-sol）" width="96%">
  <br>
  <sub><strong>ホームダッシュボード＆ステータス概要</strong> — 隔離 Debian VM、ローカル/BYOM モデル選択、プラグイン管理、ライブデスクトッププレビュー。</sub>
</div>

---

## クイックインストールと検証

ご利用の OS 向けビルド済みパッケージを選択してください（Arch 用 `PKGBUILD` を含む全一覧は [GitHub Releases](https://github.com/Normahub/dictator-liberated/releases) にあります）：

| プラットフォーム | 形式 | 直接ダウンロード |
| :--- | :--- | :--- |
| **Windows 10/11 (`x64`)** | NSIS インストーラー（推奨） · MSI | [`Dictator_1.0.0_x64-setup.exe`](https://github.com/Normahub/dictator-liberated/releases/download/v1.0.0/Dictator_1.0.0_x64-setup.exe) · [`MSI`](https://github.com/Normahub/dictator-liberated/releases/download/v1.0.0/Dictator_1.0.0_x64_en-US.msi) |
| **Ubuntu / Debian (`x86_64`)** | `.deb` パッケージ | [`Dictator_1.0.0_amd64.deb`](https://github.com/Normahub/dictator-liberated/releases/download/v1.0.0/Dictator_1.0.0_amd64.deb) |
| **Fedora / RHEL (`x86_64`)** | `.rpm` パッケージ | [`.rpm` をダウンロード](https://github.com/Normahub/dictator-liberated/releases/download/v1.0.0/dictator-liberated-desktop-1.0.0-1.fc41.x86_64.rpm) |
| **整合性検証と全一覧** | チェックサム · リリース一覧 | [`SHA256SUMS`](https://github.com/Normahub/dictator-liberated/releases/download/v1.0.0/SHA256SUMS) · [All Releases](https://github.com/Normahub/dictator-liberated/releases) |

<details>
<summary>チェックサム検証（SHA256SUMS）とコマンドラインインストール</summary>

```bash
# Linux — リリースパッケージの SHA-256 を検証
sha256sum -c SHA256SUMS --ignore-missing

# Ubuntu / Debian へのインストール
sudo apt install ./Dictator_*_amd64.deb
```

```powershell
# Windows (PowerShell) — インストーラのハッシュを SHA256SUMS と照合
Get-FileHash .\Dictator_*_x64-setup.exe -Algorithm SHA256
```

</details>

### 初回起動（OOBE）

1. **モデル接続元を選択（BYOM）：** ローカルモデル（`Ollama` / `LM Studio`）、自身の API キー（`OpenAI`、`DeepSeek`、`Gemini`、`xAI`、`OpenRouter`、または任意の OpenAI 互換 URL）、もしくは **Norma**（`normahub.cc`）経由の 1 クリック OAuth ログインを選択します。
2. **隔離ワークスペースを構築：** 空きディスク容量を確認した後、専用の Debian VM とローカル音声認識用の **Whisper** をセットアップします。
3. **オプションのデスクトップ環境：** **XFCE + VNC** アドオンは完全オプトインであり、ユーザーが **Plugins** または **Computer** で有効化したときのみダウンロードされます。

> [!NOTE]
> Windows または Linux で `v1.0.0` を試しましたか？[GitHub Discussions #6](https://github.com/Normahub/dictator-liberated/discussions/6) で初回起動レポート（OS・仮想化方式・つまずいた点）を共有いただくか、[Issue](https://github.com/Normahub/dictator-liberated/issues) を起票してください。フィードバックは `v1.0.1` の優先度に直接反映されます。

---

## スクリーンショット

<div align="center">
  <img src="../assets/02-chat.png" alt="Dictator Liberated — VM 内ツール実行とコード差分を表示する AI チャットワークスペース（gpt-6.2-sol）" width="96%">
  <br>
  <sub><strong>AI チャットワークスペース</strong> — VM 内ツールの実行ログとインラインコード差分。</sub>
</div>

<br>

| **オンボーディング（OOBE）— Telegram 設定** | **Telegram ブリッジとアカウント管理** |
| :---: | :---: |
| ![OOBE Telegram Setup](../assets/03-oobe-telegram.png) | ![Telegram Bridge](../assets/04-telegram.png) |

<br>

<div align="center">
  <img src="../assets/demo-voice-approvals.gif" alt="Dictator Liberated — OS デスクトップ上のシステムワイドオーバーレイ：オフライン Whisper 音声 HUD とリアルタイム文字起こし入力" width="96%">
  <br>
  <sub><strong>システムワイド・オフライン音声 HUD</strong> — ローカル <code>vm-whisper</code> によるリアルタイム文字起こしとアクティブウィンドウへの直接入力。</sub>
</div>

---

## 主な機能

<table>
  <tr>
    <td width="33%" valign="top">
      <h4>隔離 Linux VM + チャット内ライブ VNC</h4>
      <code>VSOCK 8642</code> 経由の専用 Debian QEMU/KVM（Windows では WHPX）仮想マシン上で <strong>Hermes Agent</strong> を実行します。オプトインの XFCE を有効にすると、チャット横の分割ペインでライブ <strong>VNC 画面</strong>を監視・手動操作でき、ホストプロキシによる即時 <strong>Stop</strong> 中断が可能です。
    </td>
    <td width="33%" valign="top">
      <h4>ゼロシークレット VM &amp; ホストポリシープロキシ</h4>
      LLM キー、OAuth トークン、Telegram 認証情報はホスト側の OS 資格情報ストア（Secret Service / Windows Credential Manager）にのみ保存され、VM ディスクには一切書き込まれません。通信はホスト側の SSRF 保護プロキシ（<code>VSOCK 8080</code>）を通り、シークレット置換と明示的な確認カード（<code>Enter</code> キーでの承認禁止）を適用します。
    </td>
    <td width="33%" valign="top">
      <h4>オフライン音声入力 + Host MCP &amp; Telegram</h4>
      クラウドへ音声を送らない完全ローカル <strong>Whisper</strong> 音声認識とグローバル音声 HUD を搭載。ホスト側の <strong>MCP クライアント</strong>（<code>Stdio</code> + <code>Streamable HTTP</code> + <code>OAuth 2.1</code>）およびプロンプトインジェクション対策付きの双方向 <strong>Telegram</strong> 連携（BotFather + Grammers MTProto）を備えています。
    </td>
  </tr>
</table>

---

## 比較

| 項目 | **Dictator Liberated** | **Telegram (macOS)** | **Docker 移植版** |
| :--- | :--- | :--- | :--- |
| **ライセンス** | **Apache-2.0**（Rust/Tauri クリーンルーム） | MIT（公式リポジトリ） | コミュニティフォーク |
| **対応 OS** | **Linux**（`.deb` / `.rpm` / Arch）・**Windows**（`x64`） | macOS 14+ Apple Silicon のみ | Docker 経由で動作 |
| **ホスト実行環境** | **ネイティブ Rust + Tauri v2**（オンデマンド VM） | ネイティブ Swift アプリ | Docker Desktop 常駐必須 |
| **隔離方式** | **QEMU/KVM または WHPX** + `vsock` + SSRF プロキシ | Apple Virtualization | 共有カーネルコンテナ |
| **GUI・VNC** | **オプトイン XFCE + チャット内ライブ VNC** | macOS ネイティブ UI | 端末 / ヘッドレス |
| **音声入力** | **100% オフライン Whisper** | macOS 標準音声入力 | 外部ツール / なし |
| **Host MCP** | **Stdio + Streamable HTTP + OAuth 2.1（5 プリセット）** | アプリ内蔵ツール | 手動ホストスクリプト |
| **モデル（BYOM）** | **Ollama / LM Studio、任意 API キー、Norma** | 内蔵プロバイダ設定 | 環境変数設定 |

---

## BYOM と Host MCP

### ベンダーロックインなし（BYOM）

Dictator Liberated は 3 つの独立したモデル接続方式に対応しています：

1. **100% ローカル（オフライン）：** `Ollama Local` および `LM Studio` — 外部通信やトークン課金なし。
2. **自身の API キー（BYOK）：** `OpenAI`、`DeepSeek`、`Gemini`、`xAI`、`OpenRouter`、`Ollama Cloud`、または任意の **カスタム OpenAI 互換エンドポイント**。
3. **オプションのゲートウェイ（`Norma`）：** 個別アカウント設定なしで統合アクセスしたい場合、[normahub.cc](https://normahub.cc) による 1 クリック `OAuth 2.0 PKCE` サインイン（`client_id = dictator-liberated-desktop`）も利用可能です。

### Host MCP クライアントと組み込みプリセット

ホストランタイム（`crates/core/src/mcp_client.rs` および `mcp_oauth.rs`）は最大 `20` 個の外部 MCP サーバーに **Stdio**（`2024-11-05`、`31` 種のローダー/プロキシ環境変数および `17` 種の環境変数プレフィックスをサニタイズ）または **Streamable HTTP**（`2025-06-18`、`OAuth 2.1 PKCE` + SSRF チェック）で接続し、`5` つのプリセットを同梱しています：

- **Desktop UI Automation** (`agent-desktop mcp` · `Stdio`)
- **Workspace Filesystem** (`npx -y @modelcontextprotocol/server-filesystem` · `Stdio`)
- **GitHub** (`https://api.githubcopilot.com/mcp/` · `Streamable HTTP`)
- **Context7 Docs** (`https://mcp.context7.com/mcp` · `Streamable HTTP`)
- **Figma Desktop** (`http://localhost:3845/mcp` · `Streamable HTTP`)

---

## アーキテクチャと信頼モデル

```mermaid
flowchart TB
  subgraph Host["ホストデスクトップ (Rust + Tauri v2 + React 19)"]
    STT["オフライン音声認識<br/>Whisper"]
    UI["チャット + ライブ VNC<br/>+ 承認オーバーレイ"]
    Vault["OS シークレットストア<br/>Secret Service / CredMan"]
    TG["Telegram ブリッジ<br/>BotFather + MTProto"]
    Proxy["HostHttpProxy<br/>SSRF 保護 + 秘密情報除去"]
    MCP["Host MCP クライアント<br/>Stdio / HTTP / OAuth 2.1"]
  end

  subgraph Guest["隔離 Debian VM (QEMU/KVM または WHPX)"]
    Hermes["Hermes Agent<br/>127.0.0.1:8642"]
    Tools["ゲスト端末と<br/>サンドボックス領域"]
    XFCE["オプトイン XFCE<br/>+ x11vnc"]
  end

  LLM["外部 LLM API / Norma<br/>またはローカル Ollama"]

  STT -->|"オフライン音声"| UI
  UI -->|"VSOCK 8642"| Hermes
  UI <-->|"RFB 3.8 VNC"| XFCE
  Hermes --> Tools
  Hermes -->|"VSOCK 8080"| Proxy
  Hermes -->|"Host MCP"| MCP
  Vault -.->|"ホスト側のみで注入"| Proxy
  TG <-->|"単一承認ロック"| Proxy
  Proxy -->|"HTTPS (SSRF)"| LLM
```

<details>
<summary><strong>ワークスペース構成</strong></summary>

| パス | 役割 |
| :--- | :--- |
| `crates/core` | VM ライフサイクルと `cloud-init`、`HostHttpProxy`、SSRF ガード、シークレットスクラバ、Host MCP クライアント（`mcp_client.rs` / `mcp_oauth.rs`）、承認ロック、メモリ保存、サニタイズ済み診断エクスポート、更新チェック |
| `crates/platform-common` | プラットフォーム共通トレイト（HTTP、シークレットストア、VSOCK、音声、トレイ、アップデータ） |
| `crates/platform-linux` | Linux Secret Service、Wayland/X11 ホットキー/HUD/クリップボード、PipeWire/PulseAudio、KVM/VSOCK |
| `crates/platform-windows` | Windows Credential Manager、Win32 トレイ・ダイアログ、QEMU WHPX/SLIRP 転送 |
| `crates/telegram` | BotFather & Grammers MTProto 連携、承認カード、メッセージ分割 |
| `crates/cli` / `crates/setup-helper` | CLI ユーティリティおよびセットアップ補助ツール |
| `apps/desktop` | React 19 + TypeScript + Vite フロントエンド（チャット、ゼロ依存 RFB 3.8 VNC クライアント、OOBE、設定）および Tauri v2 Rust バックエンド（`apps/desktop/src-tauri`） |
| `packages/design-tokens` | 共通 UI デザイントークン |
| `packages/i18n` | 多言語リソースと RTL/複数形ヘルパー（`en`、`ru`、`uk`、`es`、`it`、`fa`） |
| [`docs/UI_FUNCTIONAL_WIREFRAME.html`](../UI_FUNCTIONAL_WIREFRAME.html) | UI 実装の基となった独立クリーンルーム HTML ワイヤーフレーム |

</details>

<details>
<summary><strong>主要セキュリティ不変条件</strong></summary>

- **ゲスト VM 内のゼロシークレット：** API キーや OAuth/Telegram トークンは VM ディスクに書き込まれません。`HostHttpProxy` がホスト側で認証情報を注入し、バッファおよび SSE ストリーミング応答からシークレット文字列を除去します。
- **単一承認ロック：** 確認ダイアログでは `Return`/`Enter` キーによる承認を**常に禁止**し、`Escape` で必ず拒否します。`AlwaysApprove` / `NeverAllow` ルールは明示的に管理され、設定からいつでも取り消せます。
- **即時 Stop キャンセル：** チャット内の Stop ボタンは VSOCK ストリームを切断し、`HostHttpProxy` で実行中の LLM 通信を直ちに中断し、残余のツール/MCP/Web 呼び出しと待機中の承認ダイアログを自動的に拒否します。
- **ホストスクリプト制御と診断データの無害化：** ホストスクリプトは `host_scripts_policy.json`（`Allow` / `Confirm` / `Deny`）に従います。診断データエクスポート機能（`crates/core/src/diagnostics.rs`）はシークレット、チャット履歴、プロンプト、IP、ユーザー名を除去します。

</details>

---

## クリーンルーム実装について

**Dictator Liberated** は、公開されている [TelegramMessenger/Dictator](https://github.com/TelegramMessenger/Dictator)（MIT、macOS 専用）の製品コンセプトを参考に、**Linux および Windows 向け**にゼロから独立して実装された**クリーンルーム実装**です。

- **プロプライエタリ資産の流用ゼロ：** バイナリの逆コンパイルやリバースエンジニアリング、プロプライエタリなソースコードや商標アイコンの複製は一切行っていません。
- **公開設計証跡：** 独立した設計プロセスを証明するため、UI 実装の出発点である [`docs/UI_FUNCTIONAL_WIREFRAME.html`](../UI_FUNCTIONAL_WIREFRAME.html) をリポジトリ内に保持しています。
- **非提携の明記：** **Norma** コントリビュータによる独立オープンソースプロジェクトであり、Telegram FZ-LLC および Telegram Messenger Inc. との提携・承認・後援関係は一切ありません。

---

## ソースからのビルドと開発

前提要件：**Rust 1.89+**、**Node.js 22+**、**pnpm 10+**、および **QEMU/KVM**（Linux）または **QEMU + WebView2**（Windows）。

<details>
<summary><strong>Ubuntu / Debian (.deb)</strong></summary>

```bash
pnpm install
bash scripts/build-ubuntu-deb.sh
# または:
pnpm build:deb
```

</details>

<details>
<summary><strong>Arch Linux</strong></summary>

```bash
pnpm install
bash scripts/build-arch-pkg.sh
# パッケージ化なしのリリースバイナリビルド:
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
<summary><strong>開発とテスト</strong></summary>

```bash
# VM を使わずにブラウザ上でモック UI をプレビュー:
pnpm dev:mock

# Rust ワークスペーステスト:
cargo test --workspace

# フロントエンドテストと本番バンドル検証:
pnpm --filter @dictator-liberated/desktop test
pnpm --filter @dictator-liberated/desktop build
```

</details>

---

## よくある質問 (FAQ)

<details open>
<summary><strong>Telegram Dictator は Linux や Windows で動作しますか？</strong></summary>

公式の `TelegramMessenger/Dictator` は Apple Silicon 搭載 macOS 14+（`Virtualization.framework`）専用です。**Dictator Liberated** は QEMU/KVM および WHPX 仮想マシンを用いて **Linux（`.deb`、`.rpm`、Arch · Wayland/X11）** と **Windows（`x64`）** 向けに独立開発された代替実装です。

</details>

<details>
<summary><strong>クラウド API なしで 100% オフライン実行できますか？</strong></summary>

はい。ローカルの **Ollama** または **LM Studio** と、VM 内のローカル **Whisper** 音声認識を組み合わせることで、プロンプト・ファイル・音声データのすべてをお使いのマシン内だけで完結できます。

</details>

<details>
<summary><strong>Docker Desktop ではなく QEMU/KVM 仮想マシンを使う理由は何ですか？</strong></summary>

QEMU/KVM（Windows では WHPX）はホストとカーネルを共有するコンテナとは異なり、ハイパーバイザと独立した Linux カーネル境界でエージェントの実行を分離します。また Rust/Tauri v2 バイナリから直接起動できるため、Docker Desktop デーモンの常駐が不要です。

</details>

<details>
<summary><strong>VM 内の AI エージェントが API キーや Telegram セッションを読むことはできますか？</strong></summary>

いいえ。API キー、OAuth トークン、Telegram BotFather/MTProto 認証情報はホスト OS の資格情報ストアにのみ暗号化保存されます。`HostHttpProxy` が `VSOCK 8080` 経由でホスト側から認証ヘッダを付与し、VM へ返す前のレスポンスおよび SSE ストリームからシークレットを除去します。

</details>

<details>
<summary><strong>Telegram 公式と提携関係はありますか？</strong></summary>

ありません。Norma のコントリビュータが保守する独立した `Apache-2.0` オープンソースプロジェクトであり、Telegram FZ-LLC や Telegram Messenger Inc. とは無関係です。

</details>

---

## 制限事項と非目標

- **AI 支援によるコードベース・`AS-IS` 提供：** 主要アーキテクチャおよびコードの多くは AI 支援開発により作成されています。機密ディレクトリへのアクセスや外部権限を付与する前にコードを確認し、検証環境でテストしてください。
- **Linux・Windows 専用：** Apple Silicon macOS には公式の MIT ライセンス版 `TelegramMessenger/Dictator` が存在するため、macOS は対象外です。
- **仮想化とディスク容量要件：** 快適な動作にはハードウェア仮想化支援（Linux `KVM` または Windows `WHPX`/`Hyper-V`。ソフトウェア `QEMU TCG` は低速になります）と、Debian VM イメージおよび Whisper 重みファイル用の数 GB の空き容量が必要です。
- **オプトイン VM デスクトップ：** XFCE + VNC はデフォルトでは同梱されず、ユーザーが選択した場合にのみダウンロードされます。
- **商用 EV コード署名なし：** ビルド済みバイナリには商用 EV 証明書による署名が付属しません。`SHA256SUMS` を検証するかソースからビルドしてください。
- **多層防御の前提：** SSRF ガードやシークレット除去はリスクを低減しますが、`Always Approve` の有効化、読み書き可能なホストフォルダ共有、個人 Telegram アカウント接続には実質的な操作権限が伴います。

---

## セキュリティとプライバシー

- **ゼロテレメトリ：** 使用状況の分析データやバックグラウンドのクラッシュテレメトリを送信しません。音声入力はローカル（`Whisper`）で処理され、キーは OS の資格情報ストアに留まります（詳細は [`PRIVACY.md`](../../PRIVACY.md) を参照）。
- **脆弱性報告：** セキュリティ上の問題は公開 GitHub Issue に**投稿せず**、[GitHub Security Advisories](https://github.com/Normahub/dictator-liberated/security/advisories) または **`security@normahub.cc`** へご連絡ください（詳細は [`SECURITY.md`](../../.github/SECURITY.md) を参照）。

---

## ライセンス

**Apache License 2.0** に基づいて公開されています（`Copyright 2026 Norma Contributors (Dictator Liberated)` — 営利法人ではなく独立した個人コントリビュータにより保守）。詳細は [`LICENSE`](../../LICENSE)、[`NOTICE`](../../NOTICE)、[`THIRD_PARTY_LICENSES.md`](../../THIRD_PARTY_LICENSES.md) をご覧ください。QEMU/OVMF ランタイム配布は *mere aggregation* モデル（`GPLv2`）に従います。

コントリビューションおよびプルリクエストは [`CONTRIBUTING.md`](../../.github/CONTRIBUTING.md) と [`CODE_OF_CONDUCT.md`](../../.github/CODE_OF_CONDUCT.md) に基づき歓迎します。

<div align="center">
  <br>
  <sub>Maintained by <strong>Norma</strong> Contributors (<a href="https://normahub.cc">normahub.cc</a>) · <code>Apache-2.0</code> · Distributed <strong>AS-IS</strong></sub>
</div>
