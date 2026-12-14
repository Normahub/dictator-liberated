# Privacy Policy & Data Boundaries — Dictator Liberated

- **Last updated:** December 14, 2026
- **Maintainer status:** Distributed free of charge **AS-IS** (`Apache-2.0`) by independent contributors representing the **Norma** project ([`https://normahub.cc`](https://normahub.cc)), without a commercial legal entity.
- **Privacy & Security contact:** [`security@normahub.cc`](mailto:security@normahub.cc) · **Norma Account / 152-ФЗ requests:** [`manager@normahub.cc`](mailto:manager@normahub.cc)

> **Кратко по-русски:** Dictator Liberated не содержит рекламных трекеров и фоновой телеметрии. Микрофон (Whisper/TinyASR), ВМ, история чатов и секреты в OS Vault работают локально на вашем ПК. При входе через опциональный шлюз **Norma** (`normahub.cc`) действуют [`/legal/dictator`](https://normahub.cc/legal/dictator), [`/terms`](https://normahub.cc/terms), [`/privacy`](https://normahub.cc/privacy) и [`/152-fz`](https://normahub.cc/152-fz). При использовании локальных моделей (`Ollama`/`LM Studio`) или собственных ключей (BYOK / Telegram MTProto / MCP) данные уходят напрямую выбранному вами сервису без участия серверов Norma.

---

## 1. Three-Contour Architecture (Strict Separation of Data)

Dictator Liberated cleanly separates local desktop processing from optional network gateways:

### Contour 1 — 100% Local Desktop App & Isolated VM
- **Zero hidden analytics or crash telemetry:** the desktop binary sends no usage analytics, ad pixels, behavioral telemetry, or automatic crash reports.
- **Voice dictation (`crates/core/src/dictation/*`):** microphone capture starts only on your explicit hotkey or button press (`release_mic_when_idle = true` by default). Raw audio stays on your machine and is transcribed locally inside the VM via **Whisper** (`faster-whisper`) or **TinyASR** (unless you explicitly switch to your OS built-in dictation engine, which is governed by your OS vendor's policy). Transcribed text leaves the machine only if you explicitly send it to a cloud LLM or enable cloud `ai_cleanup`.
- **OS-Vaulted credentials (`vault_*`, Zero-Secret Guest VM):** API keys, OAuth tokens, and personal Telegram `MTProto` `auth_key_hex` sessions are encrypted strictly inside your OS credential store (**freedesktop Secret Service** on Linux, **DPAPI + Windows Credential Manager** on Windows) and are never written to the guest VM disk.
- **Local memory & opt-in usage logs (`memory.rs`, `usage_log.rs`):** persistent memory stays on your disk (with a built-in `>= 12`-digit filter to block accidental card/document numbers). Local usage counters are **opt-in (`enabled = false` by default)**, retain data for up to 30 days on your disk only, and clear immediately when disabled.
- **Manual sanitized diagnostics (`diagnostics.rs`):** local logs (up to 14 days) stay on your disk. When you explicitly export a diagnostics bundle, `SecretScrubber` strips API keys, chats, prompts, IP addresses, and home usernames; diagnostics are never uploaded automatically.

### Contour 2 — Optional Norma OAuth Gateway (`normahub.cc`)
If you voluntarily sign in via **Norma OAuth (`RFC 7636 PKCE`, `client_id = dictator-liberated-desktop`)**:
- `https://normahub.cc/oauth/authorize` and `https://api.normahub.cc/oauth/token` issue a user API key (`nr_hub_…`), which is then stored locally in your OS Secret Vault.
- **Localization & Hybrid Inference:** The primary user account database for `normahub.cc` is physically hosted inside the Russian Federation (**Russian Federal Law No. 152-FZ Art. 18(5)**). Model requests routed through `api.normahub.cc` operate on a **hybrid architecture** — inference runs on Norma's own compute pool and/or external AI model providers (including cross-border routing) strictly within the minimal technical payload required for generation and billing, without exposing your account or payment credentials.
- **No Third-Party Personal Data or Protected Secrets in Cloud Prompts:** You agree not to submit through the Norma cloud API gateway any third-party personal data without a valid legal basis, nor any medical, banking, trade, state, or other legally protected secrets.
- Desktop legal terms, platform terms, non-refundable welcome test credits (`$0.05`), paid-balance refunds, and personal data handling under Russian Federal Law **No. 152-FZ** are governed by [`https://normahub.cc/legal/dictator`](https://normahub.cc/legal/dictator), [`https://normahub.cc/terms`](https://normahub.cc/terms), [`https://normahub.cc/privacy`](https://normahub.cc/privacy), and [`https://normahub.cc/152-fz`](https://normahub.cc/152-fz).
- Under `152-fz`: subject requests are handled within **10 business days** via [`manager@normahub.cc`](mailto:manager@normahub.cc), and account deletion completes within **30 calendar days** (subject to mandatory financial/dispute retention).

### Contour 3 — Local BYOM & Direct Third-Party Integrations
- **Local models (`Ollama`, `LM Studio`):** traffic stays strictly on localhost / your LAN.
- **Direct BYOK providers (`OpenAI`, `DeepSeek`, `Gemini`, `xAI`, `OpenRouter`, custom OpenAI-compatible URLs):** prompts flow from `HostHttpProxy` directly to the endpoint you configured under that provider's terms; Norma servers never inspect or proxy BYOK traffic.
- **Telegram Bridge (`BotFather` + optional `Grammers MTProto`):** sessions stay strictly in your OS Vault, secret chats (`secret_chat_ids`) and Telegram verification code chat `777000` are hard-blocked. Connections go directly to Telegram servers from your IP/device.
- **Optional Integrations (`Google Gmail/Calendar OAuth`, `Bland AI` outbound telephony *(temporarily disabled in release `v1.0.0` pending testing)*, `Host MCP` servers):** enabled solely on explicit user action; governed by the respective third-party provider's privacy terms and your local permissions.

---

## 2. Periodic Background Update Check

By default (every **6 hours**, configurable/disableable), the desktop updater checks the public GitHub Releases API (`https://api.github.com/repos/Normahub/dictator-liberated/releases/latest`) for new releases and cryptographic checksums. Standard HTTPS request metadata (your IP address and `User-Agent`) is handled by GitHub, Inc. under the [GitHub Privacy Statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement).

---

## 3. User Permissions, Autonomous Execution & Third-Party Risk

Because Dictator Liberated executes commands and connects to external accounts on your behalf:
- **Host folder sharing & `AlwaysApprove`:** granting `Read-Write` access to host folders, enabling persistent `AlwaysApprove` rules, or exposing host scripts grants real execution capability — review security boundaries carefully and maintain backups before enabling write permissions.
- **Telegram `MTProto`:** connecting a personal account, configuring auto-replies, or automating actions occurs voluntarily from your own IP and remains subject to **Telegram Terms of Service** (you bear sole responsibility for rate limits/`FloodWait` or account restrictions).
- **Optional outbound telephony (`Bland AI`, `telephony.rs`):** **temporarily disabled in release `v1.0.0` pending testing.** Whenever enabled in future releases or custom source builds (`BYOK`-only; developers are not a telecom carrier), initiating voice calls requires sole user compliance with all telecommunications, anti-spam/robocall laws (including RF 126-FZ Art. 44.1, RF 38-FZ Art. 18(1), US TCPA/FCC), AI disclosure, lawful call-recording consent (including RF Criminal Code Art. 138 and RF Civil Code Art. 152.2), and emergency-number bans.
- **AI-generated output (`AS-IS`):** verify critical code, commands, and factual statements before acting on agent responses.

---

## 4. Contacts

- **Security & Desktop Privacy Questions:** [`security@normahub.cc`](mailto:security@normahub.cc)
- **Norma Account, Billing & 152-FZ Data Requests:** [`manager@normahub.cc`](mailto:manager@normahub.cc)
