import { createTranslator, normalizeLocale, type SupportedLocale } from '@dictator-liberated/i18n';
import { useEffect, useMemo, useState } from 'react';
import type { AnyScreenStateId, ScreenId } from '../../bridge/types';
import { ChevronLeftIcon, ChevronRightIcon, SearchIcon, SparkleIcon } from './Icons';
import { Badge, Button, Card, SectionHeader } from './Primitives';
import './ui.css';

export type TipCategory =
  | 'Dictation'
  | 'Messaging & Bot'
  | 'VM & Computer'
  | 'Security & Vault'
  | 'Models & Routing'
  | 'Plugins & MCP'
  | 'Memory & Learning'
  | 'Automation';

export interface CapabilityTip {
  readonly id: string;
  readonly category: TipCategory;
  readonly title: string;
  readonly description: string;
  readonly targetScreen: ScreenId;
  readonly targetState?: AnyScreenStateId;
  readonly actionLabel: string;
}

export const TIP_CATEGORIES: readonly TipCategory[] = [
  'Dictation',
  'Messaging & Bot',
  'VM & Computer',
  'Security & Vault',
  'Models & Routing',
  'Plugins & MCP',
  'Memory & Learning',
  'Automation',
] as const;

const CATEGORY_I18N_KEYS: Record<
  TipCategory,
  | 'tips.categories.dictation'
  | 'tips.categories.messaging'
  | 'tips.categories.vm'
  | 'tips.categories.security'
  | 'tips.categories.models'
  | 'tips.categories.plugins'
  | 'tips.categories.memory'
  | 'tips.categories.automation'
> = {
  Dictation: 'tips.categories.dictation',
  'Messaging & Bot': 'tips.categories.messaging',
  'VM & Computer': 'tips.categories.vm',
  'Security & Vault': 'tips.categories.security',
  'Models & Routing': 'tips.categories.models',
  'Plugins & MCP': 'tips.categories.plugins',
  'Memory & Learning': 'tips.categories.memory',
  Automation: 'tips.categories.automation',
};

const RAW_TIPS: readonly (readonly [
  TipCategory,
  string,
  string,
  ScreenId,
  AnyScreenStateId,
  string,
])[] = [
  // Dictation (14 tips)
  ['Dictation', 'Hold or Double-Tap Trigger', 'Hold your hotkey to speak, or double-tap to lock hands-free dictation.', 'screen-dictation', 'ready', 'Open Dictation'],
  ['Dictation', '450ms Pre-Roll Buffer', 'Captures 450ms before your key press so opening syllables are never clipped.', 'screen-hud', 'hidden-armed', 'Preview HUD'],
  ['Dictation', 'Multi-Language Detection', 'Automatic mode compares candidate languages and locks onto what you speak.', 'screen-dictation', 'ready', 'Speech Engine'],
  ['Dictation', 'Automatic Local Fallback', 'If live speech fails on quiet clips, your local computer retries automatically.', 'screen-hud', 'error-silence', 'View Fallback'],
  ['Dictation', 'Low-Latency Live Preview', 'Streams live partial words into the floating pill while you speak.', 'screen-dictation', 'ready', 'Speech Settings'],
  ['Dictation', 'Password Field Bypass', 'Focused password fields automatically skip AI cleanup and paste actions.', 'screen-hud', 'insertion', 'Inspect Safety'],
  ['Dictation', 'Cleanup Guardrails', 'AI transcript cleanup preserves your wording and original language without inventing content.', 'screen-dictation', 'cleanup-policy', 'Cleanup Policy'],
  ['Dictation', 'Preserve Your Clipboard', 'Restores your copied clipboard content automatically after inserting text.', 'screen-dictation', 'mic-expanded', 'Pasting Options'],
  ['Dictation', 'Avoid Bluetooth Microphone Drop', 'Prefer built-in or USB microphones so system audio stays crisp.', 'screen-dictation', 'mic-expanded', 'Mic Settings'],
  ['Dictation', 'On-Demand vs Always-Ready Mic', 'Choose between capturing only while dictating or keeping a warm buffer ready.', 'screen-dictation', 'mic-expanded', 'Configure Mic'],
  ['Dictation', 'Silence Output While Speaking', 'Lowers other audio while you dictate and restores it safely when finished.', 'screen-dictation', 'mic-expanded', 'Audio Ducking'],
  ['Dictation', 'Flow, Pulse & Sweep HUD', 'Pick Flow, Pulse, or Sweep animation; Reduce Motion simplifies cleanly to a fade.', 'screen-hud', 'cleanup', 'Preview Styles'],
  ['Dictation', 'Right-to-Left Text Support', 'Persian and RTL transcripts align naturally in the floating dictation pill.', 'screen-hud', 'transcribing', 'Inspect Pill'],
  ['Dictation', 'Guided Dictation Practice', 'Interactive coaching helps calibrate hold timing and microphone levels live.', 'screen-onboarding', 'step4', 'Open Practice'],

  // Messaging & Bot (14 tips)
  ['Messaging & Bot', 'Protected Bot Token', 'Your @BotFather token stays stored in your OS keyring and out of logs.', 'screen-messaging', 'bot-disabled-token', 'Bot Setup'],
  ['Messaging & Bot', 'One-Time Pairing Code', 'Link your Telegram chat securely with a single-use verification code.', 'screen-messaging', 'bot-pairing', 'View Pairing'],
  ['Messaging & Bot', 'Brute-Force Protection', 'Repeated invalid pairing attempts lock temporarily and expire the code automatically.', 'screen-messaging', 'bot-pairing', 'Security Rules'],
  ['Messaging & Bot', 'Conflict Recovery', 'Detects conflicting bot webhooks automatically so replies continue arriving smoothly.', 'screen-messaging', 'bot-pairing', 'Bot Status'],
  ['Messaging & Bot', 'Clean Long Replies', 'Long Telegram answers split cleanly across messages without breaking formatting.', 'screen-messaging', 'bot-pairing', 'View Status'],
  ['Messaging & Bot', 'Multi-Photo Grouping', 'Albums sent in quick succession are grouped together into a single clear request.', 'screen-messaging', 'policy-matrix', 'Messaging'],
  ['Messaging & Bot', 'Group Mention Controls', 'Choose how replies work in shared groups, from private drafts to posting directly.', 'screen-messaging', 'bot-pairing', 'Group Mode'],
  ['Messaging & Bot', 'Desktop & Telegram Approvals', 'High-risk actions can be approved from either Desktop notifications or Telegram.', 'screen-messaging', 'policy-matrix', 'Approvals'],
  ['Messaging & Bot', 'Protected Chats', 'Official Telegram service alerts, secret chats, and blocked chats always stay off-limits.', 'screen-messaging', 'policy-matrix', 'Hard Rules'],
  ['Messaging & Bot', 'Full Access Safeguards', 'Even with Full Access enabled, deletions, blocks, and privacy changes ask first.', 'screen-messaging', 'full-access', 'Inspect Policy'],
  ['Messaging & Bot', 'Policy Integrity Check', 'Unexpected policy file modifications automatically pause remote writes until reviewed.', 'screen-messaging', 'tamper-seal', 'Policy Recovery'],
  ['Messaging & Bot', 'Message History Cap', 'Limit how many recent messages can be read at once, between 5 and 100 items.', 'screen-messaging', 'policy-matrix', 'Adjust Cap'],
  ['Messaging & Bot', 'Filterable Activity Log', 'Review every allowed, approved, declined, and blocked action with JSON export.', 'screen-messaging', 'activity-log', 'Activity Log'],
  ['Messaging & Bot', 'Personal Account Link', 'Sign in with QR code or phone number to work with personal chats and folders.', 'screen-messaging', 'bot-pairing', 'Personal Account'],

  // VM & Computer (14 tips)
  ['VM & Computer', 'Isolated Workspace Lifecycle', 'Monitor setup, starting, running, and paused states from the Computer screen.', 'screen-computer', 'running-stats', 'VM Overview'],
  ['VM & Computer', 'Verified System Layers', 'Workspace images are checksum-verified before starting on your machine.', 'screen-home', 'step2-pairing', 'Setup Status'],
  ['VM & Computer', 'External Drive Storage', 'Move heavy workspace storage to an external drive while keeping keys and config local.', 'screen-computer', 'external-migration', 'Storage'],
  ['VM & Computer', 'Safe Drive Unplug Protection', 'Pauses the virtual computer cleanly before unplugging so work is never corrupted.', 'screen-computer', 'external-migration', 'Unplug Guard'],
  ['VM & Computer', 'Pre-Reset Backups', 'Resets keep recent backup copies for 7 days so you can restore anytime.', 'screen-computer', 'snapshot-reset', 'Snapshots'],
  ['VM & Computer', 'Expandable Virtual Disk', 'Increase virtual disk capacity up to 512 GB whenever your projects grow.', 'screen-computer', 'running-stats', 'VM Resources'],
  ['VM & Computer', 'Automatic Memory Reclaim', 'Reclaims unused memory after idle periods so your host computer stays fast.', 'screen-computer', 'running-stats', 'Telemetry'],
  ['VM & Computer', 'Safe Pending Restarts', 'Resource changes queue cleanly and apply only after active turns finish.', 'screen-computer', 'running-stats', 'Queue Status'],
  ['VM & Computer', 'Interactive Remote Desktop', 'Watch the desktop passively or take keyboard and mouse control; press Ctrl+Alt to release.', 'screen-computer', 'takeover-active', 'Desktop View'],
  ['VM & Computer', 'Detached Desktop Window', 'Open the virtual desktop in its own window while keeping the computer running.', 'screen-computer', 'passive-thumbnail', 'Detached Mode'],
  ['VM & Computer', 'Built-in Diagnostic Console', 'Run quick checks like system info, disk usage, and memory right from Desktop view.', 'screen-computer', 'takeover-active', 'Console'],
  ['VM & Computer', 'Background Process Monitor', 'Inspect active background processes running inside your virtual computer.', 'screen-computer', 'running-stats', 'Processes'],
  ['VM & Computer', 'Custom Guest Packages', 'Install extra developer packages inside your virtual computer workspace.', 'screen-computer', 'running-stats', 'Packages'],
  ['VM & Computer', 'Power-Friendly Telemetry', 'Live resource polling pauses automatically when Settings is minimized or hidden.', 'screen-computer', 'activity-log', 'Activity Tail'],

  // Security & Vault (13 tips)
  ['Security & Vault', 'Sealed Policy Protection', 'Policy files are cryptographically sealed in your OS Secret Vault so tampering is caught automatically.', 'screen-messaging', 'tamper-seal', 'Policy'],
  ['Security & Vault', 'Safe Confirmation Defaults', 'Destructive confirmations never confirm on accidental Enter presses.', 'screen-host-desktop', 'os-granted', 'Host Safety'],
  ['Security & Vault', 'Escape Always Declines', 'Pressing Escape on any permission prompt immediately cancels the request.', 'screen-host-desktop', 'os-granted', 'Inspect Rules'],
  ['Security & Vault', 'OS Keyring Integration', 'Stores API keys and secrets inside your operating system keyring.', 'screen-secrets', 'stored-masked', 'Vault Status'],
  ['Security & Vault', 'Automatic Secret Redaction', 'Saved secrets are scrubbed automatically from logs and model outputs.', 'screen-secrets', 'empty', 'Secrets Vault'],
  ['Security & Vault', 'Host-Only Secret Isolation', 'Keep sensitive credentials strictly on the host so the virtual environment never sees them.', 'screen-secrets', 'stored-masked', 'Manage Slots'],
  ['Security & Vault', 'Just-in-Time Credential Requests', 'When a credential is missing, Dictator pauses and asks you to supply or decline it.', 'screen-secrets', 'agent-requested', 'Review Request'],
  ['Security & Vault', 'Untrusted Content Isolation', 'External web and message content is isolated to prevent prompt injection.', 'screen-messaging', 'policy-matrix', 'Security Rules'],
  ['Security & Vault', 'Private Network Protections', 'Custom AI endpoints validate addresses to block unsafe redirects to local services.', 'screen-model', 'local-custom-forms', 'Proxy Guards'],
  ['Security & Vault', 'Controlled Outbound Network', 'All workspace internet traffic routes through host-controlled egress filters.', 'screen-computer', 'running-stats', 'Firewall'],
  ['Security & Vault', 'Integrity Monitoring', 'Continuously watches critical startup files and alerts you to unexpected changes.', 'screen-tray', 'error', 'Integrity'],
  ['Security & Vault', 'Scoped Host Actions', 'Allow or require approval for notifications, volume, notes, calendar, and web links.', 'screen-host-desktop', 'os-granted', 'Host Scripts'],
  ['Security & Vault', 'Verified Pairing Seals', 'Pairing state is verified with your local keyring instead of plain config flags.', 'screen-messaging', 'bot-pairing', 'Pairing Seal'],

  // Models & Routing (13 tips)
  ['Models & Routing', 'Auto-Clearing Key Inputs', 'Leaving the Model page clears unsaved API key inputs from memory automatically.', 'screen-model', 'key-unsaved', 'Test Behavior'],
  ['Models & Routing', 'Host-Only API Keys', 'Real API keys never enter the virtual computer; requests proxy securely through the host.', 'screen-model', 'unconfigured', 'Proxy Security'],
  ['Models & Routing', 'Instant Model Switching', 'Changing your primary or fast model takes effect immediately with no restart needed.', 'screen-model', 'configured', 'Model Config'],
  ['Models & Routing', 'Fast-Lane Routing', 'Short quick questions automatically route to your fast model for lower latency.', 'screen-model', 'configured', 'Fast Lane'],
  ['Models & Routing', 'Adjustable Reasoning Effort', 'Balance response speed against deeper reasoning effort on supported models.', 'screen-model', 'configured', 'Effort Level'],
  ['Models & Routing', 'Account OAuth Support', 'Sign in with ChatGPT account OAuth when available or switch to an API key.', 'screen-model', 'oauth-pending', 'OAuth Flow'],
  ['Models & Routing', 'Local Server Discovery', 'Automatically detects running Ollama or LM Studio instances and loads available models.', 'screen-model', 'local-health', 'Local Health'],
  ['Models & Routing', 'Daily Request Cap', 'Set an optional daily completion limit that resets cleanly at midnight.', 'screen-model', 'quota-eval', 'Quota Cap'],
  ['Models & Routing', 'Separate Background Quota', 'Memory organization uses a dedicated background budget apart from your chats.', 'screen-model', 'quota-eval', 'View Quotas'],
  ['Models & Routing', 'Offline Air-Gap Mode', 'Disable internet access inside the virtual computer while keeping local models running.', 'screen-model', 'vm-internet-off', 'Air-Gap Mode'],
  ['Models & Routing', 'Custom Endpoint Validation', 'Requires HTTPS for remote servers while permitting HTTP for local LAN servers.', 'screen-model', 'local-custom-forms', 'Custom URL'],
  ['Models & Routing', 'Live Connection Probe', 'Measure actual response latency against your configured provider in one click.', 'screen-model', 'quota-eval', 'Run Probe'],
  ['Models & Routing', 'Quality Evaluation Suites', 'Verify end-to-end reliability and response speed directly from the Model screen.', 'screen-model', 'quota-eval', 'View Evals'],

  // Plugins & MCP (13 tips)
  ['Plugins & MCP', 'Built-In Tool Add-Ons', 'Install speech, document, browser, and coding tools inside your virtual workspace.', 'screen-plugins', 'install-progress', 'View Add-Ons'],
  ['Plugins & MCP', 'Safe Tool Environment', 'Custom MCP servers start with sanitized environment variables for safety.', 'screen-plugins', 'host-mcp', 'MCP Security'],
  ['Plugins & MCP', 'Connect Custom MCP Servers', 'Import HTTPS URLs, local commands, or JSON configs to extend capabilities.', 'screen-plugins', 'host-mcp', 'Import MCP'],
  ['Plugins & MCP', 'Per-Tool Allow/Confirm/Deny', 'Control Read vs Interact permissions independently for every connected MCP server.', 'screen-plugins', 'host-mcp', 'Tool Rules'],
  ['Plugins & MCP', 'Managed Tool Permissions', 'Review and toggle tool access anytime from the Plugins & Tools screen.', 'screen-plugins', 'host-mcp', 'Manage Tools'],
  ['Plugins & MCP', 'Live Install Logs', 'Follow step-by-step progress while workspace add-ons install.', 'screen-plugins', 'install-progress', 'Install Queue'],
  ['Plugins & MCP', 'Smart Retry Handling', 'Failed add-on installs back off automatically and let you retry when ready.', 'screen-plugins', 'failure-backoff', 'Retry Queue'],
  ['Plugins & MCP', 'Workspace Services', 'Manage installed workspace add-ons and integrations in one clean place.', 'screen-plugins', 'install-progress', 'Services'],
  ['Plugins & MCP', 'One-Click Removal', 'Remove unused MCP servers or workspace add-ons cleanly anytime.', 'screen-plugins', 'install-progress', 'Manage Add-Ons'],
  ['Plugins & MCP', 'Calendar & Contacts Adapters', 'Connect OS-native PIM adapters on supported desktop environments.', 'screen-host-desktop', 'optional-adapters', 'PIM Adapters'],
  ['Plugins & MCP', 'Optional Desktop Bridges', 'Unsupported adapters hide cleanly without breaking other desktop workflows.', 'screen-host-desktop', 'optional-adapters', 'Adapters'],
  ['Plugins & MCP', 'Visual Action Cursors', 'Shows clear cursor overlays when host desktop automation assists you.', 'screen-host-desktop', 'os-granted', 'Cursor Overlay'],
  ['Plugins & MCP', 'Custom MCP Management', 'Add, inspect, or remove local and remote MCP servers directly from Host MCPs.', 'screen-plugins', 'host-mcp', 'Host MCPs'],

  // Memory & Learning (12 tips)
  ['Memory & Learning', '400 Saved Memories', 'Remembers up to 400 concise facts across categories and trims unused items first.', 'screen-memory', 'saved-memories', 'Saved Memory'],
  ['Memory & Learning', 'Sensitive Number Guard', 'Blocks saving credit card or long numeric strings into plain memory.', 'screen-memory', 'saved-memories', 'Test Guard'],
  ['Memory & Learning', 'Semantic Local Recall', 'Matches relevant memories by meaning using local embeddings.', 'screen-memory', 'learned-knowledge', 'Deep Recall'],
  ['Memory & Learning', 'Immediate Usage Wipe', 'Turning off Learn-from-messaging clears stored messaging usage history immediately.', 'screen-memory', 'learn-toggle-off', 'Usage Toggle'],
  ['Memory & Learning', 'Clean Memory Reset', 'Clearing memories discards in-flight background recalls so old context cannot return.', 'screen-memory', 'clear-confirm', 'Clear Policy'],
  ['Memory & Learning', 'Learned Turn Shortcuts', 'Speeds up recurring multi-step routines automatically.', 'screen-memory', 'learned-knowledge', 'View Recipes'],
  ['Memory & Learning', 'Adaptive Tool Lessons', 'Learns tool corrections automatically and forgets stale lessons when tools update.', 'screen-memory', 'learned-knowledge', 'View Lessons'],
  ['Memory & Learning', 'Periodic Reflection', 'Summarizes helpful new preferences automatically after active sessions.', 'screen-memory', 'saved-memories', 'Run Review'],
  ['Memory & Learning', 'Resilient Keyword Fallback', 'Falls back smoothly to keyword search whenever embeddings are unavailable.', 'screen-memory', 'learned-knowledge', 'Memory Status'],
  ['Memory & Learning', 'Concise Editable Facts', 'Every saved memory stays short, readable, and easy to forget anytime.', 'screen-memory', 'saved-memories', 'Add Memory'],
  ['Memory & Learning', 'Local Privacy First', 'All memory storage and recall stays on your own computer.', 'screen-memory', 'empty-state', 'Requirements'],
  ['Memory & Learning', 'Phrasebook Shortcuts', 'Learns your frequent commands for faster everyday responses.', 'screen-memory', 'learned-knowledge', 'Shortcuts'],

  // Automation (13 tips)
  ['Automation', 'Multi-Agent Tasks', 'Coordinate specialized assistants from your Home command center.', 'screen-home', 'step3-ready', 'Command Center'],
  ['Automation', 'Long-Running Goals', 'Track multi-step goal sessions with built-in time and turn limits.', 'screen-home', 'step3-ready', 'Home'],
  ['Automation', 'Read-Only Planning', 'Preview execution plans before making changes to files or accounts.', 'screen-home', 'step3-ready', 'Home'],
  ['Automation', 'Clear Tray Status', 'Tray status highlights pending secrets, Telegram status, and VM health at a glance.', 'screen-tray', 'attention', 'Tray Attention'],
  ['Automation', 'Scheduled Nightly Updates', 'Keeps background tools updated during idle hours with safe rollback.', 'screen-home', 'step3-ready', 'Home'],
  ['Automation', 'Verified App Updates', 'Checks cryptographic signatures automatically before preparing any app update.', 'screen-home', 'step3-ready', 'Home'],
  ['Automation', 'Defer Updates While Busy', 'Never restarts while you are dictating, provisioning, or mid-conversation.', 'screen-home', 'step3-ready', 'Home'],
  ['Automation', 'Redacted Support Diagnostics', 'Creates a scrubbed diagnostics bundle with secrets automatically removed.', 'screen-computer', 'running', 'Computer'],
  ['Automation', 'Setup Guide Anytime', 'Reopen the guided setup assistant whenever you connect a new AI or account.', 'screen-home', 'fresh', 'Home Setup'],
  ['Automation', 'Quick Connection Checks', 'Verify AI providers, Telegram, and virtual workspace readiness from Home.', 'screen-home', 'step3-ready', 'Home Check'],
  ['Automation', 'Filterable Model Dropdowns', 'Type to filter discovered models from any connected provider.', 'screen-model', 'configured', 'Pick Model'],
  ['Automation', 'Safe Storage Migration', 'Move workspace storage cleanly between local and external drives.', 'screen-computer', 'external-migration', 'Storage'],
  ['Automation', 'Pause Agent in Messaging', 'Pause or resume Telegram agent actions anytime from the Messaging Permissions screen.', 'screen-messaging', 'bot-pairing', 'Messaging'],
];

const RU_TIPS: readonly (readonly [string, string, string])[] = [
  // Dictation (14)
  ['Удержание или двойное нажатие', 'Удерживайте горячую клавишу во время речи или нажмите дважды для записи без удержания.', 'Открыть диктовку'],
  ['Буфер предыстории 450 мс', 'Захватывает 450 мс до нажатия клавиши, чтобы первые слоги никогда не обрезались.', 'Предпросмотр HUD'],
  ['Мультиязычное определение', 'Автоматический режим сравнивает языки-кандидаты и фиксируется на языке вашей речи.', 'Движок речи'],
  ['Автоматический локальный резерв', 'Если распознавание на тихих фрагментах не сработало, локальный компьютер повторит попытку.', 'Резервный режим'],
  ['Потоковый предпросмотр текста', 'Отображает распознаваемые слова в плавающей ленте в реальном времени во время речи.', 'Настройки речи'],
  ['Обход полей паролей', 'В полях паролей автоматически пропускаются AI-очистка и вставка текста.', 'Проверить защиту'],
  ['Ограничители AI-очистки', 'AI-очистка сохраняет ваши формулировки и исходный язык, ничего не додумывая.', 'Политика очистки'],
  ['Сохранение буфера обмена', 'Автоматически восстанавливает прежнее содержимое буфера обмена после вставки текста.', 'Параметры вставки'],
  ['Защита от падения качества Bluetooth', 'Отдавайте приоритет встроенному или USB-микрофону, чтобы звук оставался чётким.', 'Настройки микрофона'],
  ['Микрофон по запросу или всегда', 'Выбирайте между захватом только при диктовке и постоянно тёплым буфером.', 'Настроить микрофон'],
  ['Приглушение звука при диктовке', 'Снижает громкость остального звука на время речи и безопасно возвращает её после.', 'Приглушение звука'],
  ['Стили HUD: Поток, Пульс и Волна', 'Выберите анимацию «Поток», «Пульс» или «Волна»; при Reduce Motion остаётся плавное проявление.', 'Стили HUD'],
  ['Поддержка текста справа налево', 'Персидский и другие RTL-тексты естественно выравниваются в плавающей ленте диктовки.', 'Проверить ленту'],
  ['Интерактивная тренировка диктовки', 'Пошаговая практика помогает откалибровать время удержания и уровень микрофона вживую.', 'Открыть практику'],

  // Messaging & Bot (14)
  ['Защищённый токен бота', 'Токен @BotFather хранится в системном хранилище ключей ОС и никогда не попадает в логи.', 'Настройка бота'],
  ['Одноразовый код привязки', 'Безопасно привяжите ваш чат Telegram с помощью одноразового кода подтверждения.', 'Проверить привязку'],
  ['Защита от перебора', 'Повторные неверные попытки привязки временно блокируются, а код автоматически сгорает.', 'Правила защиты'],
  ['Восстановление при конфликтах', 'Автоматически устраняет конфликты вебхуков, чтобы ответы продолжали приходить стабильно.', 'Статус бота'],
  ['Аккуратное разбиение длинных ответов', 'Длинные ответы в Telegram делятся на части без повреждения форматирования.', 'Открыть статус'],
  ['Группировка нескольких фото', 'Альбомы, отправленные подряд, объединяются в один понятный запрос.', 'Мессенджер'],
  ['Управление упоминаниями в группах', 'Выбирайте, как бот отвечает в общих чатах: от личных черновиков до прямой отправки.', 'Режим групп'],
  ['Подтверждения на ПК и в Telegram', 'Важные действия можно подтверждать как через уведомления на рабочем столе, так и в Telegram.', 'Подтверждения'],
  ['Защищённые чаты', 'Системные уведомления Telegram, секретные чаты и заблокированные диалоги всегда защищены.', 'Жёсткие правила'],
  ['Предохранители полного доступа', 'Даже при включённом полном доступе удаление, блокировки и смена приватности требуют запроса.', 'Проверить политику'],
  ['Контроль целостности политики', 'При несанкционированном изменении файла политики удалённая запись сразу приостанавливается.', 'Восстановление'],
  ['Ограничение истории сообщений', 'Ограничьте число читаемых за раз сообщений в диапазоне от 5 до 100.', 'Настроить лимит'],
  ['Фильтруемый журнал действий', 'Просматривайте каждое разрешённое, одобренное, отклонённое и заблокированное действие с экспортом JSON.', 'Журнал действий'],
  ['Подключение личного аккаунта', 'Войдите по QR-коду или номеру телефона для работы с личными чатами и папками.', 'Личный аккаунт'],

  // VM & Computer (14)
  ['Жизненный цикл изолированной среды', 'Отслеживайте настройку, запуск, работу и паузу виртуального компьютера в разделе «Компьютер».', 'Обзор ВМ'],
  ['Проверка системных слоёв', 'Образы рабочего пространства проходят проверку контрольных сумм перед запуском.', 'Статус настройки'],
  ['Хранилище на внешнем диске', 'Перенесите тяжёлые файлы ВМ на внешний диск, оставив ключи и настройки локально.', 'Хранилище'],
  ['Защита при извлечении диска', 'Чисто ставит виртуальный компьютер на паузу до отключения диска, исключая повреждение данных.', 'Защита диска'],
  ['Резервные копии перед сбросом', 'При сбросе сохраняются резервные копии на 7 дней, чтобы вы могли откатиться в любой момент.', 'Снимки'],
  ['Расширяемый виртуальный диск', 'Увеличивайте объём виртуального диска до 512 ГБ по мере роста ваших проектов.', 'Ресурсы ВМ'],
  ['Автоматический возврат памяти', 'Освобождает неиспользуемую память после простоя, чтобы основной компьютер оставался быстрым.', 'Телеметрия'],
  ['Безопасный отложенный перезапуск', 'Изменения ресурсов ставятся в очередь и применяются только после завершения активных шагов.', 'Статус очереди'],
  ['Интерактивный удалённый рабочий стол', 'Наблюдайте за экраном или перехватывайте клавиатуру и мышь; для освобождения нажмите Ctrl+Alt.', 'Рабочий стол'],
  ['Отдельное окно рабочего стола', 'Откройте виртуальный рабочий стол в отдельном окне, не останавливая работу компьютера.', 'Отдельное окно'],
  ['Встроенная диагностическая консоль', 'Выполняйте быстрые проверки системы, диска и памяти прямо во вкладке «Рабочий стол».', 'Консоль'],
  ['Монитор фоновых процессов', 'Просматривайте активные фоновые процессы, запущенные внутри виртуального компьютера.', 'Процессы'],
  ['Дополнительные гостевые пакеты', 'Устанавливайте нужные пакеты разработчика прямо в среду виртуального компьютера.', 'Пакеты'],
  ['Экономичная телеметрия', 'Опрос ресурсов автоматически ставится на паузу, когда окно настроек скрыто или свёрнуто.', 'Лента активности'],

  // Security & Vault (13)
  ['Криптографическая защита политик', 'Файлы политик запечатаны в системном хранилище, поэтому внешние изменения сразу обнаруживаются.', 'Политика'],
  ['Безопасное поведение Enter', 'Диалоги опасных подтверждений никогда не одобряются случайным нажатием Enter.', 'Защита хоста'],
  ['Escape всегда отклоняет', 'Нажатие Escape в любом запросе разрешения немедленно отменяет операцию.', 'Проверить правила'],
  ['Интеграция с хранилищем ключей ОС', 'Хранит API-ключи и секреты внутри защищённого системного хранилища ОС.', 'Статус хранилища'],
  ['Автоматическое скрытие секретов', 'Сохранённые секреты автоматически вырезаются из журналов и ответов моделей.', 'Хранилище секретов'],
  ['Изоляция секретов только на хосте', 'Держите чувствительные ключи строго на хосте, чтобы гостевая среда их не видела.', 'Управление слотами'],
  ['Запрос учётных данных по требованию', 'Если нужный секрет отсутствует, Dictator приостанавливается и просит ввести или отклонить запрос.', 'Открыть запрос'],
  ['Изоляция недоверенного контента', 'Внешние веб-страницы и сообщения изолируются для защиты от prompt-инъекций.', 'Правила защиты'],
  ['Защита локальной сети (SSRF)', 'Пользовательские AI-эндпоинты проверяют адреса, блокируя опасные редиректы на локальные службы.', 'Защита прокси'],
  ['Контролируемый исходящий трафик', 'Весь интернет-трафик среды проходит через фильтры исходящего доступа на хосте.', 'Межсетевой экран'],
  ['Мониторинг целостности', 'Непрерывно отслеживает критические файлы запуска и предупреждает о неожиданных правках.', 'Целостность'],
  ['Разграничение действий на хосте', 'Разрешайте или требуйте подтверждения для уведомлений, громкости, заметок, календаря и ссылок.', 'Скрипты хоста'],
  ['Криптографические пломбы привязки', 'Состояние привязки проверяется через системный keyring вместо обычных флагов конфигурации.', 'Пломба привязки'],

  // Models & Routing (13)
  ['Автоочистка несохранённых ключей', 'При уходе со страницы «Модель» несохранённый ввод API-ключа мгновенно очищается из памяти.', 'Проверить защиту'],
  ['API-ключи только на хосте', 'Настоящие ключи никогда не попадают в ВМ — запросы безопасно проксируются через хост.', 'Безопасность прокси'],
  ['Мгновенное переключение модели', 'Смена основной или быстрой модели вступает в силу сразу без перезапуска.', 'Конфигурация'],
  ['Маршрутизация быстрого канала', 'Короткие простые вопросы автоматически направляются в быструю модель для меньшей задержки.', 'Быстрый канал'],
  ['Настройка глубины рассуждений', 'Балансируйте скорость ответа и глубину рассуждения для поддерживаемых моделей.', 'Уровень усилий'],
  ['Вход по OAuth в аккаунт', 'Авторизуйтесь через OAuth аккаунта ChatGPT или используйте отдельный API-ключ.', 'Вход OAuth'],
  ['Поиск локальных серверов', 'Автоматически находит запущенные Ollama или LM Studio и подгружает доступные модели.', 'Состояние локально'],
  ['Дневной лимит запросов', 'Задайте необязательный дневной лимит ответов с автоматическим сбросом в полночь.', 'Лимит запросов'],
  ['Отдельная квота для памяти', 'Фоновая обработка памяти использует собственный бюджет, не расходуя лимит ваших чатов.', 'Квоты'],
  ['Автономный режим без интернета', 'Отключите интернет внутри виртуального компьютера, сохраняя работу локальных моделей.', 'Автономный режим'],
  ['Проверка пользовательских серверов', 'Требует HTTPS для внешних серверов и разрешает HTTP для локальных адресов в LAN.', 'Свой URL'],
  ['Живая проверка соединения', 'Измеряйте реальную задержку ответа настроенного провайдера в один клик.', 'Запустить тест'],
  ['Наборы оценки качества', 'Проверяйте сквозную стабильность и скорость отклика прямо на экране «Модель».', 'Открыть оценки'],

  // Plugins & MCP (13)
  ['Встроенные модули инструментов', 'Устанавливайте инструменты речи, документов, браузера и разработки внутрь рабочей среды.', 'Открыть модули'],
  ['Безопасная среда запуска MCP', 'Пользовательские MCP-серверы запускаются с очищенными переменными окружения.', 'Защита MCP'],
  ['Подключение своих MCP-серверов', 'Импортируйте HTTPS-ссылки, локальные команды или JSON-конфигурации для расширения функций.', 'Импорт MCP'],
  ['Права Allow/Confirm/Deny на инструмент', 'Настраивайте права чтения и взаимодействия отдельно для каждого MCP-сервера.', 'Правила инструментов'],
  ['Управляемый доступ к инструментам', 'Просматривайте и переключайте права инструментов в любой момент на экране плагинов.', 'Управление'],
  ['Живые логи установки', 'Следите за пошаговым прогрессом во время установки модулей рабочего пространства.', 'Очередь установки'],
  ['Умные повторы при сбоях', 'Неудачные установки автоматически выдерживают паузу и позволяют повторить попытку позже.', 'Повторы'],
  ['Сервисы рабочего пространства', 'Управляйте установленными модулями и интеграциями среды в одном месте.', 'Сервисы'],
  ['Удаление в один клик', 'Чисто удаляйте неиспользуемые MCP-серверы или модули виртуального компьютера в любой момент.', 'Модули ВМ'],
  ['Адаптеры календаря и контактов', 'Подключайте системные PIM-адаптеры на поддерживаемых рабочих столах.', 'PIM-адаптеры'],
  ['Опциональные мосты рабочего стола', 'Неподдерживаемые адаптеры аккуратно скрываются, не мешая остальным сценариям.', 'Адаптеры'],
  ['Визуальные курсоры действий', 'Показывает наглядный оверлей курсора, когда автоматизация помогает вам на рабочем столе.', 'Оверлей курсора'],
  ['Управление пользовательскими MCP', 'Добавляйте, проверяйте и удаляйте локальные и удалённые MCP-серверы прямо из Host MCP.', 'Host MCP'],

  // Memory & Learning (12)
  ['До 400 сохранённых фактов', 'Запоминает до 400 кратких фактов по категориям, вытесняя редко используемые.', 'Память'],
  ['Фильтр чувствительных чисел', 'Блокирует сохранение номеров банковских карт и длинных числовых строк в обычную память.', 'Проверить фильтр'],
  ['Локальный смысловой поиск', 'Находит нужные воспоминания по смыслу с помощью локальных векторных эмбеддингов.', 'Глубокий поиск'],
  ['Мгновенная очистка истории', 'Отключение обучения по сообщениям немедленно удаляет накопленную историю использования.', 'Переключатель'],
  ['Чистый сброс памяти', 'Очистка памяти отменяет незавершённые фоновые запросы, чтобы старый контекст не вернулся.', 'Политика сброса'],
  ['Выученные быстрые сценарии', 'Автоматически ускоряет повторяющиеся многошаговые рутины.', 'Открыть рецепты'],
  ['Адаптивные уроки инструментов', 'Запоминает исправления для инструментов и автоматически забывает устаревшие уроки при обновлении.', 'Открыть уроки'],
  ['Периодическая рефлексия', 'Автоматически обобщает полезные предпочтения после активных сессий.', 'Запустить обзор'],
  ['Резервный поиск по ключевым словам', 'Плавно переключается на поиск по ключевым словам, если эмбеддинги недоступны.', 'Статус памяти'],
  ['Краткие редактируемые факты', 'Каждое воспоминание остаётся коротким, понятным и легко удаляется в любой момент.', 'Добавить факт'],
  ['Локальная приватность прежде всего', 'Всё хранение и поиск по памяти выполняются исключительно на вашем компьютере.', 'Требования'],
  ['Словарь быстрых команд', 'Запоминает ваши частые команды для более быстрых повседневных ответов.', 'Быстрые команды'],

  // Automation (13)
  ['Мультиагентные задачи', 'Координируйте специализированных помощников из командного центра на Главной.', 'Командный центр'],
  ['Длительные цели', 'Отслеживайте многошаговые задачи со встроенными лимитами времени и итераций.', 'Главная'],
  ['Планирование без изменений', 'Просматривайте план выполнения до внесения правок в файлы или аккаунты.', 'Главная'],
  ['Наглядный статус в трее', 'Иконка в трее сразу показывает запрошенные секреты, статус Telegram и здоровье ВМ.', 'Статус в трее'],
  ['Ночные обновления по расписанию', 'Поддерживает фоновые инструменты в актуальном состоянии ночью с безопасным откатом.', 'Политика обновлений'],
  ['Проверенные обновления приложения', 'Автоматически проверяет криптографические подписи перед подготовкой любого обновления.', 'Обновления'],
  ['Отложенный перезапуск при занятости', 'Никогда не перезапускается во время диктовки, настройки ВМ или активного диалога.', 'Отложенное'],
  ['Очищенная диагностика поддержки', 'Формирует архив диагностики, автоматически удаляя все секреты и ключи.', 'Экспорт архива'],
  ['Мастер настройки в любой момент', 'Открывайте пошаговый мастер заново при подключении нового ИИ или аккаунта.', 'Главная'],
  ['Быстрая проверка подключений', 'Проверяйте готовность ИИ-провайдеров, Telegram и виртуального пространства с Главной.', 'Проверка'],
  ['Фильтруемые списки моделей', 'Начните ввод, чтобы быстро отфильтровать модели любого подключённого провайдера.', 'Выбрать модель'],
  ['Безопасный перенос хранилища', 'Перемещайте файлы рабочего пространства между локальным и внешним дисками без потерь.', 'Хранилище'],
  ['Пауза агента в сообщениях', 'В любой момент поставьте на паузу или возобновите действия агента в Telegram в разделе разрешений.', 'Сообщения'],
];

export const CAPABILITY_TIPS: readonly CapabilityTip[] = RAW_TIPS.map(
  ([category, title, description, targetScreen, targetState, actionLabel], index) => ({
    id: `tip-${String(index + 1).padStart(3, '0')}`,
    category,
    title,
    description,
    targetScreen,
    targetState,
    actionLabel,
  }),
);

function detectDomLocale(): SupportedLocale {
  if (typeof document === 'undefined') return 'en';
  return normalizeLocale(document.documentElement.getAttribute('lang'));
}

export interface TipViewerProps {
  readonly onTryTip?: (tip: CapabilityTip) => void;
  readonly initialCategory?: TipCategory | 'All';
  readonly compact?: boolean;
  readonly locale?: SupportedLocale;
}

export function TipViewer({
  onTryTip,
  initialCategory = 'All',
  compact = false,
  locale,
}: TipViewerProps) {
  const [domLocale, setDomLocale] = useState<SupportedLocale>(() => detectDomLocale());

  useEffect(() => {
    if (locale || typeof document === 'undefined') return undefined;
    setDomLocale(detectDomLocale());
    if (typeof MutationObserver === 'undefined') return undefined;
    const observer = new MutationObserver(() => {
      setDomLocale(detectDomLocale());
    });
    observer.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ['lang'],
    });
    return () => {
      observer.disconnect();
    };
  }, [locale]);

  const resolvedLocale = normalizeLocale(locale ?? domLocale);
  const tr = useMemo(() => createTranslator(resolvedLocale), [resolvedLocale]);
  const isRu = resolvedLocale === 'ru';

  const [category, setCategory] = useState<TipCategory | 'All'>(initialCategory);
  const [query, setQuery] = useState('');
  const [spotlightIndex, setSpotlightIndex] = useState(0);
  const [paused, setPaused] = useState(false);

  const tOpt = (key: string, fallback: string): string => {
    const res = (tr.t as (k: string) => string)(key);
    return res === key ? fallback : res;
  };

  const localizedTips = useMemo(() => {
    return CAPABILITY_TIPS.map((tip, index) => {
      const categoryLabel = tOpt(CATEGORY_I18N_KEYS[tip.category], tip.category);
      if (isRu) {
        const ruTuple = RU_TIPS[index];
        if (ruTuple) {
          return {
            tip: {
              ...tip,
              title: ruTuple[0],
              description: ruTuple[1],
              actionLabel: ruTuple[2],
            },
            categoryLabel,
          };
        }
      }
      return { tip, categoryLabel };
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [isRu, tr]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return localizedTips.filter(({ tip, categoryLabel }) => {
      if (category !== 'All' && tip.category !== category) {
        return false;
      }
      if (!q) return true;
      return (
        tip.title.toLowerCase().includes(q) ||
        tip.description.toLowerCase().includes(q) ||
        categoryLabel.toLowerCase().includes(q) ||
        tip.category.toLowerCase().includes(q)
      );
    });
  }, [localizedTips, category, query]);

  const safeIndex = filtered.length === 0 ? 0 : spotlightIndex % filtered.length;
  const activeEntry = filtered[safeIndex] ?? null;
  const activeTip = activeEntry?.tip ?? null;

  useEffect(() => {
    if (paused || filtered.length <= 1 || !activeTip) {
      return undefined;
    }
    // 7-22s adaptive tip dwell duration per wireframe spec
    const dwellMs = Math.max(7000, Math.min(22000, 7000 + activeTip.description.length * 80));
    const timer = window.setTimeout(() => {
      setSpotlightIndex((i) => (i + 1) % filtered.length);
    }, dwellMs);
    return () => {
      window.clearTimeout(timer);
    };
  }, [paused, filtered.length, activeTip]);

  return (
    <Card className="sen-tip-viewer" data-testid="tip-viewer">
      <SectionHeader
        icon={<SparkleIcon size={16} />}
        title={tOpt('tips.title', `Capability Tips Explorer (${CAPABILITY_TIPS.length} Tips)`)}
        subtitle={tOpt(
          'tips.subtitle',
          'Hover pauses auto-advance (7–22s). Filter by capability area or search keywords.',
        )}
        actions={
          <Badge tone="primary" mono data-testid="tip-count-badge">
            {filtered.length} / {CAPABILITY_TIPS.length}
          </Badge>
        }
      />

      <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8, alignItems: 'center' }}>
        <div className="sen-input-group" style={{ flex: '1 1 220px' }}>
          <span
            style={{
              position: 'absolute',
              insetInlineStart: 10,
              color: 'var(--text-muted)',
              display: 'inline-flex',
              pointerEvents: 'none',
            }}
          >
            <SearchIcon size={14} />
          </span>
          <input
            type="search"
            className="sen-input"
            style={{ paddingInlineStart: 32 }}
            aria-label={isRu ? 'Поиск по советам и возможностям' : 'Search capability tips'}
            placeholder={tOpt(
              'tips.searchPlaceholder',
              'Search 105+ tips (e.g. whisper, telegram, snapshot, mcp)…',
            )}
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setSpotlightIndex(0);
            }}
          />
        </div>
      </div>

      <div
        style={{ display: 'flex', flexWrap: 'wrap', gap: 6 }}
        role="group"
        aria-label={isRu ? 'Категории советов' : 'Tip categories'}
      >
        <Button
          size="sm"
          variant={category === 'All' ? 'primary' : 'secondary'}
          onClick={() => {
            setCategory('All');
            setSpotlightIndex(0);
          }}
        >
          {tOpt('tips.allCategory', 'All')} ({CAPABILITY_TIPS.length})
        </Button>
        {TIP_CATEGORIES.map((cat) => (
          <Button
            key={cat}
            size="sm"
            variant={category === cat ? 'primary' : 'secondary'}
            onClick={() => {
              setCategory(cat);
              setSpotlightIndex(0);
            }}
          >
            {tOpt(CATEGORY_I18N_KEYS[cat], cat)}
          </Button>
        ))}
      </div>

      {activeTip && activeEntry ? (
        <div
          className="sen-tip-spotlight"
          onMouseEnter={() => {
            setPaused(true);
          }}
          onMouseLeave={() => {
            setPaused(false);
          }}
        >
          <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8 }}>
            <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
              <Badge tone="primary">{activeEntry.categoryLabel}</Badge>
              <Badge mono>{activeTip.id.toUpperCase()}</Badge>
            </div>
            <div style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}>
              <Button
                size="sm"
                aria-label={isRu ? 'Предыдущий совет' : 'Previous tip'}
                onClick={() => {
                  setSpotlightIndex((i) => (i - 1 + filtered.length) % filtered.length);
                }}
              >
                <ChevronLeftIcon size={14} />
              </Button>
              <Button
                size="sm"
                aria-label={isRu ? 'Следующий совет' : 'Next tip'}
                onClick={() => {
                  setSpotlightIndex((i) => (i + 1) % filtered.length);
                }}
              >
                <ChevronRightIcon size={14} />
              </Button>
            </div>
          </div>
          <div style={{ fontSize: 13.5, fontWeight: 650 }}>{activeTip.title}</div>
          <div style={{ fontSize: 12.5, color: 'var(--text-secondary)', lineHeight: 1.45 }}>
            {activeTip.description}
          </div>
          {onTryTip ? (
            <div style={{ display: 'flex', justifyContent: 'flex-end' }}>
              <Button
                size="sm"
                variant="primary"
                onClick={() => {
                  onTryTip(activeTip);
                }}
              >
                {activeTip.actionLabel}
              </Button>
            </div>
          ) : null}
        </div>
      ) : (
        <div className="sen-selectmenu-empty" data-testid="tip-empty-state">
          <div>{tOpt('tips.emptyTitle', 'No matching tips')}</div>
          <div style={{ fontSize: 11.5, marginTop: 4, opacity: 0.8 }}>
            {tOpt('tips.emptyHint', 'Try clearing your search or selecting a different category.')}
          </div>
        </div>
      )}

      {!compact && filtered.length > 0 ? (
        <div className="sen-tip-grid" data-testid="tip-grid">
          {filtered.map(({ tip, categoryLabel }, idx) => (
            <div key={tip.id} className="sen-tip-item">
              <div style={{ display: 'flex', justifyContent: 'space-between', gap: 6 }}>
                <Badge tone={idx === safeIndex ? 'primary' : 'neutral'}>{categoryLabel}</Badge>
                <span style={{ fontSize: 10.5, fontFamily: 'var(--font-mono)', color: 'var(--text-muted)' }}>
                  {tip.id}
                </span>
              </div>
              <div style={{ fontSize: 12.5, fontWeight: 650 }}>{tip.title}</div>
              <div style={{ fontSize: 11.5, color: 'var(--text-secondary)', flex: 1 }}>
                {tip.description}
              </div>
              {onTryTip ? (
                <div style={{ display: 'flex', justifyContent: 'flex-end', marginTop: 4 }}>
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() => {
                      setSpotlightIndex(idx);
                      onTryTip(tip);
                    }}
                  >
                    {tip.actionLabel}
                  </Button>
                </div>
              ) : null}
            </div>
          ))}
        </div>
      ) : null}
    </Card>
  );
}
