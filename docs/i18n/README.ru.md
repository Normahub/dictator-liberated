<div align="center">

<h1>Dictator Liberated</h1>

[English](../../README.md) · [简体中文](README.zh-CN.md) · **Русский** · [日本語](README.ja.md)

<p>
  <strong>Открытая clean-room альтернатива Telegram Dictator для Linux и Windows на Rust и Tauri v2: изолированная Linux-ВМ (QEMU/KVM и WHPX), zero-secret хост-прокси, живой VNC-экран прямо в чате, 100% офлайновая диктовка (Whisper), Host MCP, мост Telegram и честный BYOM (Ollama, LM Studio или любой OpenAI-совместимый API).</strong>
  <br>
  <sub>Проект <strong>Norma</strong> (<a href="https://normahub.cc">normahub.cc</a>) · Открытая clean-room реализация (<code>Apache-2.0</code>) · Распространяется строго <strong>«КАК ЕСТЬ» (AS-IS)</strong>.</sub>
</p>

<p>
  <img src="https://img.shields.io/badge/Platforms-Linux%20%26%20Windows-18181B?style=flat-square" alt="Linux и Windows">
  <img src="https://img.shields.io/badge/Stack-Rust%20%C2%B7%20Tauri%20v2-18181B?style=flat-square" alt="Rust и Tauri v2">
  <img src="https://img.shields.io/badge/License-Apache--2.0-27272A?style=flat-square" alt="Лицензия Apache-2.0">
  <img src="https://img.shields.io/badge/Implementation-Clean--Room-27272A?style=flat-square" alt="Clean-Room реализация">
</p>

<p>
  <a href="https://github.com/Normahub/dictator-liberated/releases/download/v1.0.0/Dictator_1.0.0_x64-setup.exe"><img src="https://img.shields.io/badge/%D0%A1%D0%BA%D0%B0%D1%87%D0%B0%D1%82%D1%8C-Windows%20(.exe)-18181B?style=flat-square" alt="Скачать Windows (.exe)"></a>
  <a href="https://github.com/Normahub/dictator-liberated/releases/download/v1.0.0/Dictator_1.0.0_amd64.deb"><img src="https://img.shields.io/badge/%D0%A1%D0%BA%D0%B0%D1%87%D0%B0%D1%82%D1%8C-Linux%20(.deb)-18181B?style=flat-square" alt="Скачать Linux (.deb)"></a>
  <a href="https://github.com/Normahub/dictator-liberated/releases/download/v1.0.0/dictator-liberated-desktop-1.0.0-1.fc41.x86_64.rpm"><img src="https://img.shields.io/badge/%D0%A1%D0%BA%D0%B0%D1%87%D0%B0%D1%82%D1%8C-Linux%20(.rpm)-18181B?style=flat-square" alt="Скачать Linux (.rpm)"></a>
  <a href="https://github.com/Normahub/dictator-liberated/discussions/6"><img src="https://img.shields.io/badge/%D0%A4%D0%B8%D0%B4%D0%B1%D0%B5%D0%BA-Discussions%20%236-27272A?style=flat-square" alt="Discussions #6"></a>
  <a href="https://t.me/nhubcc"><img src="https://img.shields.io/badge/Telegram-%40nhubcc-27272A?style=flat-square" alt="Telegram (@nhubcc)"></a>
</p>

<p>
  <a href="#быстрая-установка-и-проверка">Установка</a> ·
  <a href="#скриншоты">Скриншоты</a> ·
  <a href="#ключевые-возможности">Возможности</a> ·
  <a href="#сравнение">Сравнение</a> ·
  <a href="#byom-и-host-mcp">BYOM и MCP</a> ·
  <a href="#архитектура-и-модель-доверия">Архитектура</a> ·
  <a href="#сборка-из-исходников-и-разработка">Сборка</a> ·
  <a href="#частые-вопросы-faq">FAQ</a> ·
  <a href="#ограничения-и-границы-применимости">Ограничения</a> ·
  <a href="#безопасность-и-приватность">Безопасность</a> ·
  <a href="#лицензия">Лицензия</a>
</p>

</div>

<div align="center">
  <!-- Сюда при желании можно вставить нативный GitHub <video src="https://github.com/user-attachments/assets/..."></video> из docs/assets/dictator-promo-ru-clean.mp4 -->
  <img src="../assets/dictator-promo-ru-teaser.gif" alt="Dictator Liberated — промо-обзор: изолированная ВМ Debian, AI-чат, живой VNC, мост Telegram и офлайн-голос Whisper" width="96%">
  <br>
  <sub>Промо-обзор Dictator Liberated: изолированная ВМ Debian, чат с агентом, живой VNC и офлайн-голос · <a href="../assets/dictator-promo-ru-clean.mp4">Смотреть полный промо-ролик 24с 1080p (MP4)</a></sub>
</div>

---

## Быстрая установка и проверка

Выберите готовый установщик под свою ОС ([все сборки в GitHub Releases](https://github.com/Normahub/dictator-liberated/releases), включая `PKGBUILD` для Arch в `scripts/`):

| Платформа | Формат пакета | Прямая ссылка |
| :--- | :--- | :--- |
| **Windows 10/11 (`x64`)** | Установщик NSIS (рекомендуется) · MSI | [Скачать `Dictator_1.0.0_x64-setup.exe`](https://github.com/Normahub/dictator-liberated/releases/download/v1.0.0/Dictator_1.0.0_x64-setup.exe) · [`MSI`](https://github.com/Normahub/dictator-liberated/releases/download/v1.0.0/Dictator_1.0.0_x64_en-US.msi) |
| **Ubuntu / Debian (`x86_64`)** | Пакет `.deb` | [Скачать `Dictator_1.0.0_amd64.deb`](https://github.com/Normahub/dictator-liberated/releases/download/v1.0.0/Dictator_1.0.0_amd64.deb) |
| **Fedora / RHEL (`x86_64`)** | Пакет `.rpm` | [Скачать `.rpm`](https://github.com/Normahub/dictator-liberated/releases/download/v1.0.0/dictator-liberated-desktop-1.0.0-1.fc41.x86_64.rpm) |
| **Проверка и все сборки** | Контрольные суммы · Архив релизов | [`SHA256SUMS`](https://github.com/Normahub/dictator-liberated/releases/download/v1.0.0/SHA256SUMS) · [Все релизы](https://github.com/Normahub/dictator-liberated/releases) |

<details>
<summary>Проверка контрольных сумм (SHA256SUMS) и установка через терминал</summary>

```bash
# Linux — проверка хеша релиза
sha256sum -c SHA256SUMS --ignore-missing

# Установка на Ubuntu / Debian
sudo apt install ./Dictator_*_amd64.deb
```

```powershell
# Windows (PowerShell) — проверка хеша установщика с SHA256SUMS
Get-FileHash .\Dictator_*_x64-setup.exe -Algorithm SHA256
```

</details>

### Первый запуск (OOBE)

1. **Выберите источник моделей (BYOM):** подключите локальную модель (`Ollama` / `LM Studio`), свой API-ключ (`OpenAI`, `DeepSeek`, `Gemini`, `xAI`, `OpenRouter` или любой OpenAI-совместимый URL) либо авторизуйтесь в 1 клик через OAuth **Norma** (`normahub.cc`).
2. **Разверните изолированную среду:** мастер проверит свободное место на диске, скачает и поднимет выделенную Debian-ВМ и установит локальный **Whisper** для офлайн-диктовки.
3. **Опциональный рабочий стол ВМ:** графическое окружение **XFCE + VNC** ставится **строго по запросу** — его можно включить вручную в разделе **Плагины VM** или **Компьютер**.

> [!NOTE]
> Пробовали `v1.0.0` на Windows или Linux? Оставьте короткий отчёт о первом запуске (ОС, режим виртуализации, что сработало или не завелось) в [GitHub Discussions #6](https://github.com/Normahub/dictator-liberated/discussions/6), откройте [Issue](https://github.com/Normahub/dictator-liberated/issues) или следите за обновлениями в [Telegram (`@nhubcc`)](https://t.me/nhubcc) — от этих отчётов напрямую зависит приоритет задач `v1.0.1`.

---

## Скриншоты

<div align="center">
  <img src="../assets/01-home.png" alt="Dictator Liberated — главный экран, сводка статуса ВМ и выбранная модель (gpt-6.2-sol)" width="96%">
  <br>
  <sub><strong>Главный экран и статус ВМ</strong> — быстрые действия, состояние виртуальной машины и выбранная модель (<code>gpt-6.2-sol</code>).</sub>
</div>

<br>

<div align="center">
  <img src="../assets/02-chat.png" alt="Dictator Liberated — чат с агентом, выполнение инструментов в ВМ и дифф кода (gpt-6.2-sol)" width="96%">
  <br>
  <sub><strong>Чат с агентом</strong> — выполнение команд в ВМ и встроенный дифф изменений.</sub>
</div>

<br>

| **Онбординг (OOBE) — настройка Telegram** | **Мост Telegram и управление аккаунтом** |
| :---: | :---: |
| ![OOBE настройка Telegram](../assets/03-oobe-telegram.png) | ![Настройки Telegram](../assets/04-telegram.png) |

<br>

<div align="center">
  <img src="../assets/demo-voice-approvals.gif" alt="Dictator Liberated — системные оверлеи поверх рабочего стола ОС: офлайновый голосовой HUD Whisper и вставка текста" width="96%">
  <br>
  <sub><strong>Системный офлайн-оверлей голоса (HUD)</strong> — локальная диктовка <code>vm-whisper</code> и вставка текста в любое активное окно.</sub>
</div>

---

## Ключевые возможности

<table>
  <tr>
    <td width="33%" valign="top">
      <h4>Изолированная Linux-ВМ + живой VNC в чате</h4>
      Запускает <strong>Hermes Agent</strong> внутри отдельной Debian-машины на QEMU/KVM (или WHPX) по VSOCK (<code>8642</code>). По желанию пользователя доустанавливается XFCE-окружение с живой <strong>VNC-панелью справа прямо в чате</strong> — видно каждый шаг агента, можно перехватить мышь/клавиатуру и мгновенно прервать ход кнопкой <strong>Стоп</strong>.
    </td>
    <td width="33%" valign="top">
      <h4>Zero-Secret ВМ и хостовый политик-прокси</h4>
      API-ключи, OAuth-токены и сессии Telegram лежат только на хосте (OS Keychain / Secret Service / Windows Credential Manager) и никогда не попадают на диск ВМ. Трафик идёт через хостовый SSRF-прокси (<code>VSOCK 8080</code>) со скраббингом секретов и окнами подтверждений (<code>Enter</code> никогда не подтверждает).
    </td>
    <td width="33%" valign="top">
      <h4>Офлайн-диктовка + Host MCP и Telegram</h4>
      100% локальное распознавание речи <strong>Whisper</strong> без отправки аудио в облако и глобальный голосовой HUD. На хосте встроен клиент <strong>Host MCP</strong> (<code>Stdio</code> + <code>Streamable HTTP</code> + <code>OAuth 2.1</code>) и двусторонний мост <strong>Telegram</strong> (BotFather + Grammers MTProto) с защитой от prompt-injection.
    </td>
  </tr>
</table>

---

## Сравнение

| Критерий | **Dictator Liberated** | **Telegram (macOS)** | **Форки на Docker** |
| :--- | :--- | :--- | :--- |
| **Лицензия и код** | **Apache-2.0** (clean-room Rust/Tauri) | MIT (официальный репо) | Форки сообщества |
| **Платформы** | **Linux** (`.deb`, `.rpm`, Arch) и **Windows** (`x64`) | Только macOS 14+ (M-чипы) | Win/macOS через Docker |
| **Рантайм хоста** | **Нативный Rust + Tauri v2** (ВМ по запросу) | Нативное Swift-приложение | Фоновый Docker Desktop |
| **Изоляция** | **QEMU/KVM или WHPX** + `vsock` + SSRF-прокси | Apple Virtualization | Контейнер (общее ядро) |
| **Живой GUI / VNC** | **Опциональный XFCE + VNC-панель в чате** | Нативный интерфейс macOS | Терминал / без GUI |
| **Голосовой ввод** | **100% офлайн Whisper** | Диктовка macOS | Внешний / нет |
| **Host MCP** | **Stdio + Streamable HTTP + OAuth 2.1 (5 пресетов)** | Встроенные инструменты | Ручные скрипты |
| **Модели (BYOM)** | **Ollama / LM Studio, свой API-ключ, Norma** | Встроенные провайдеры | Через переменные env |

---

## BYOM и Host MCP

### Без привязки к провайдеру (BYOM)

Dictator одинаково работает в трёх сценариях:

1. **100% локально и бесплатно:** `Ollama Local` и `LM Studio` — запросы не покидают ваш компьютер.
2. **Свой API-ключ (BYOK):** прямые ключи к `OpenAI`, `DeepSeek`, `Gemini`, `xAI`, `OpenRouter`, `Ollama Cloud` или любой **Custom OpenAI-совместимый URL**.
3. **Быстрый вход через `Norma` (опционально):** авторизация в 1 клик (`OAuth 2.0 PKCE`) на [normahub.cc](https://normahub.cc) (`client_id = dictator-liberated-desktop`) для работы без VPN и зарубежных карт.

### Host MCP-клиент и готовые пресеты

Хостовый клиент (`crates/core/src/mcp_client.rs` и `mcp_oauth.rs`) подключает до `20` MCP-серверов по **Stdio** (`2024-11-05`, с блокировкой `31` системной переменной и `17` префиксов окружения) или **Streamable HTTP** (`2025-06-18`, `OAuth 2.1 PKCE` + SSRF-фильтр) и содержит `5` готовых пресетов:

- **Desktop UI Automation** (`agent-desktop mcp` · `Stdio`)
- **Workspace Filesystem** (`npx -y @modelcontextprotocol/server-filesystem` · `Stdio`)
- **GitHub** (`https://api.githubcopilot.com/mcp/` · `Streamable HTTP`)
- **Context7 Docs** (`https://mcp.context7.com/mcp` · `Streamable HTTP`)
- **Figma Desktop** (`http://localhost:3845/mcp` · `Streamable HTTP`)

---

## Архитектура и модель доверия

```mermaid
flowchart TB
  subgraph Host["Хостовое приложение (Rust + Tauri v2 + React 19)"]
    STT["Офлайн-STT<br/>Whisper"]
    UI["Чат + Live VNC<br/>+ Окно подтверждений"]
    Vault["Хранилище секретов ОС<br/>Secret Service / CredMan"]
    TG["Мост Telegram<br/>BotFather + MTProto"]
    Proxy["HostHttpProxy<br/>SSRF-гард + Скраббер"]
    MCP["Host MCP клиент<br/>Stdio / HTTP / OAuth 2.1"]
  end

  subgraph Guest["Изолированная Debian ВМ (QEMU/KVM или WHPX)"]
    Hermes["Hermes Agent<br/>127.0.0.1:8642"]
    Tools["Терминал и песочница<br/>внутри ВМ"]
    XFCE["Опциональный XFCE<br/>+ x11vnc"]
  end

  LLM["Внешние LLM API,<br/>Norma или локальная Ollama"]

  STT -->|"Офлайн-голос"| UI
  UI -->|"VSOCK 8642"| Hermes
  UI <-->|"RFB 3.8 VNC"| XFCE
  Hermes --> Tools
  Hermes -->|"VSOCK 8080"| Proxy
  Hermes -->|"Host MCP"| MCP
  Vault -.->|"Ключи только на хосте"| Proxy
  TG <-->|"Блокировка подтверждений"| Proxy
  Proxy -->|"HTTPS (SSRF)"| LLM
```

<details>
<summary><strong>Структура воркспейса</strong></summary>

| Путь | Назначение |
| :--- | :--- |
| `crates/core` | Жизненный цикл и провижининг ВМ, `HostHttpProxy`, SSRF-гард, скраббер секретов, Host MCP клиент (`mcp_client.rs` / `mcp_oauth.rs`), блокировка подтверждений, память, экспорт диагностики, автообновления |
| `crates/platform-common` | Общие платформенные трейты (HTTP, хранилище секретов, VSOCK, аудио, трей, апдейтер) |
| `crates/platform-linux` | Linux Secret Service, Wayland/X11 хоткеи/HUD/буфер обмена, PipeWire/PulseAudio, KVM/VSOCK |
| `crates/platform-windows` | Windows Credential Manager, Win32 трей и диалоги, транспорт QEMU WHPX/SLIRP |
| `crates/telegram` | Транспорт BotFather и Grammers MTProto, карточки подтверждений, разбиение сообщений |
| `crates/cli` и `crates/setup-helper` | CLI-утилиты и помощник первоначальной настройки |
| `apps/desktop` | Фронтенд React 19 + TypeScript + Vite (чат, RFB 3.8 VNC-клиент, OOBE, настройки) и Tauri v2 бэкенд (`apps/desktop/src-tauri`) |
| `packages/design-tokens` | Общие дизайн-токены интерфейса |
| `packages/i18n` | Каталог локализаций, плюрализация и RTL-утилиты (`en`, `ru`, `uk`, `es`, `it`, `fa`) |
| [`docs/UI_FUNCTIONAL_WIREFRAME.html`](../UI_FUNCTIONAL_WIREFRAME.html) | Автономный HTML-вайрфрейм (открытый артефакт clean-room проектирования) |

</details>

<details>
<summary><strong>Ключевые инварианты безопасности</strong></summary>

- **Zero-Secret ВМ:** API-ключи и токены никогда не записываются на диск виртуальной машины; `HostHttpProxy` подставляет их только на стороне хоста и очищает ответы (включая потоковый SSE) от утечек секретов.
- **Строгие подтверждения:** `Return`/`Enter` **никогда** не подтверждает опасное действие, а `Escape` всегда отклоняет; правила `AlwaysApprove` / `NeverAllow` хранятся явно и отзываются в настройках.
- **Мгновенный «Стоп»:** кнопка остановки в чате обрывает VSOCK-поток, немедленно прерывает активный LLM-запрос в `HostHttpProxy`, отклоняет хвостовые вызовы инструментов/MCP/сети и закрывает ожидающие окна подтверждения.
- **Хост-скрипты и обезличенная диагностика:** запуск хост-скриптов контролируется политикой `host_scripts_policy.json` (`Allow` / `Confirm` / `Deny`); экспорт диагностики (`crates/core/src/diagnostics.rs`) удаляет секреты, тексты чатов, промпты, IP и имя пользователя ОС.

</details>

---

## Clean-Room происхождение

**Dictator Liberated** — это **независимая clean-room реализация** публичной продуктовой концепции [TelegramMessenger/Dictator](https://github.com/TelegramMessenger/Dictator) (MIT, только macOS), написанная с нуля для **Linux и Windows**.

- **Без заимствования чужого кода и ассетов:** не использовались декомпиляция, реверс-инжиниринг или проприетарные графические ресурсы.
- **Прозрачная история проектирования:** файл [`docs/UI_FUNCTIONAL_WIREFRAME.html`](../UI_FUNCTIONAL_WIREFRAME.html) специально оставлен в репозитории как исходный функциональный HTML-макет, с которого независимо реализовывался интерфейс.
- **Без аффилиации:** проект развивают независимые разработчики сообщества **Norma**; продукт никак не связан с `Telegram FZ-LLC` и `Telegram Messenger Inc.` и не одобрен ими.

---

## Сборка из исходников и разработка

Требования: **Rust 1.89+**, **Node.js 22+**, **pnpm 10+**, а также **QEMU/KVM** (Linux) или **QEMU + WebView2** (Windows).

<details>
<summary><strong>Ubuntu / Debian (.deb)</strong></summary>

```bash
pnpm install
bash scripts/build-ubuntu-deb.sh
# Эквивалент:
pnpm build:deb
```

</details>

<details>
<summary><strong>Arch Linux</strong></summary>

```bash
pnpm install
bash scripts/build-arch-pkg.sh
# Или сборка релизного бинарника без пакетирования:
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
<summary><strong>Разработка и тесты</strong></summary>

```bash
# Предпросмотр UI в браузере на моках (без ВМ):
pnpm dev:mock

# Тесты Rust-воркспейса:
cargo test --workspace

# Тесты фронтенда и проверка production-сборки:
pnpm --filter @dictator-liberated/desktop test
pnpm --filter @dictator-liberated/desktop build
```

</details>

---

## Частые вопросы (FAQ)

<details open>
<summary><strong>Работает ли Telegram Dictator на Linux и Windows?</strong></summary>

Оригинальный `TelegramMessenger/Dictator` поддерживает только macOS 14+ на Apple Silicon (`Virtualization.framework`). **Dictator Liberated** — независимая clean-room реализация, созданная специально для **Linux (`.deb`, `.rpm`, Arch · Wayland/X11)** и **Windows (`x64`)** поверх аппаратных ВМ QEMU/KVM и WHPX.

</details>

<details>
<summary><strong>Можно ли работать 100% офлайн без облачных API?</strong></summary>

Да. Подключите локальные серверы **Ollama** или **LM Studio** в связке со встроенным офлайн-движком распознавания речи **Whisper** внутри ВМ: промпты, файлы и аудиопоток с микрофона не покидают ваш компьютер.

</details>

<details>
<summary><strong>Зачем нужна ВМ QEMU/KVM вместо Docker Desktop?</strong></summary>

QEMU/KVM (`WHPX` на Windows) изолирует выполнение команд агента на уровне гипервизора с отдельным ядром Linux вместо контейнеров с общим ядром хоста, а также запускается нативно из бинарника Rust/Tauri v2 без фонового демона Docker Desktop.

</details>

<details>
<summary><strong>Может ли агент внутри ВМ прочитать мои API-ключи или сессию Telegram?</strong></summary>

Нет. Ключи API, OAuth-токены и сессии Telegram шифруются и хранятся строго в системном хранилище хост-ОС (`Secret Service` / `Windows Credential Manager`). Прокси `HostHttpProxy` подставляет авторизацию на стороне хоста через `VSOCK 8080` и очищает секреты из обычных и потоковых (SSE) ответов до возврата в ВМ.

</details>

<details>
<summary><strong>Связана ли команда проекта с Telegram?</strong></summary>

Нет. Dictator Liberated — независимый открытый проект сообщества Norma (`Apache-2.0`). Он не аффилирован с компаниями Telegram FZ-LLC или Telegram Messenger Inc. и не одобрен ими.

</details>

---

## Ограничения и границы применимости

- **AI-assisted кодовая база и поставка `AS-IS`:** значительная часть архитектуры и кода создана с применением AI-инструментов; проверяйте работу в своей среде до выдачи агенту доступа к важным данным.
- **Только Linux и Windows:** поддержка macOS не планируется, так как для macOS уже существует официальный открытый клиент `TelegramMessenger/Dictator` (MIT).
- **Виртуализация и диск:** для быстрой работы требуется аппаратная виртуализация (`KVM` на Linux или `WHPX`/`Hyper-V` на Windows; программный `QEMU TCG` работает медленнее) и несколько гигабайт свободного места под образ Debian-ВМ и веса Whisper.
- **Опциональный рабочий стол ВМ:** XFCE + VNC не устанавливается по умолчанию и скачивается только по явному выбору пользователя.
- **Сборки без коммерческой EV-подписи:** готовые пакеты не подписаны дорогими EV-сертификатами — всегда проверяйте `SHA256SUMS` или собирайте бинарник из исходников.
- **Эшелонированная защита требует разумной настройки:** SSRF-проверки, скраббинг секретов и изоляция ВМ снижают риски, но включение `Always Approve`, папок `read-write` или полного доступа к личному Telegram передаёт агенту реальные полномочия.

---

## Безопасность и приватность

- **Ноль телеметрии:** Dictator Liberated не собирает аналитику и не отправляет отчёты об ошибках в фоне; голос обрабатывается локально (`Whisper`), а ключи хранятся только в системном хранилище ОС (см. [`PRIVACY.md`](../../PRIVACY.md)).
- **Сообщения об уязвимостях:** **не публикуйте** уязвимости в открытых GitHub Issues — используйте [GitHub Security Advisories](https://github.com/Normahub/dictator-liberated/security/advisories) или пишите на **`security@normahub.cc`** (см. [`SECURITY.md`](../../.github/SECURITY.md)).

---

## Лицензия

Распространяется по лицензии **Apache License 2.0** (`Copyright 2026 Norma Contributors (Dictator Liberated)` — проект ведут независимые разработчики без юрлица). Подробности в файлах [`LICENSE`](../../LICENSE), [`NOTICE`](../../NOTICE) и [`THIRD_PARTY_LICENSES.md`](../../THIRD_PARTY_LICENSES.md). Поставка рантайма QEMU/OVMF организована по модели *mere aggregation* (`GPLv2`).

Участие и pull requests принимаются по правилам [`CONTRIBUTING.md`](../../.github/CONTRIBUTING.md) и [`CODE_OF_CONDUCT.md`](../../.github/CODE_OF_CONDUCT.md).

<div align="center">
  <br>
  <sub>Поддерживается командой независимых разработчиков <strong>Norma</strong> (<a href="https://normahub.cc">normahub.cc</a>) · <code>Apache-2.0</code> · Распространяется <strong>AS-IS</strong></sub>
</div>
