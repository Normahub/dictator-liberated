import { isRtlLocale } from '@dictator-liberated/i18n';
import type {
  AgentProfileFiles,
  AgentProfileTarget,
  AppSnapshot,
  AttentionAlert,
  BridgeEventMap,
  BridgeEventName,
  DesktopSettings,
  DictationShortcutStatus,
  HermesChatAttachmentInput,
  HermesChatAttachmentSummary,
  HermesChatMessage,
  HermesChatQueueUpdatedEvent,
  HermesChatStreamEvent,
  HermesContextUsage,
  HermesConversationChannel,
  HermesConversationDetail,
  HermesConversationSummary,
  HermesQueuedMessage,
  HermesToolInvocation,
  McpServerFormInput,
  McpServerTestResult,
  ModelDescriptor,
  ProviderAccount,
  ReasoningEffort,
  ReplyToastPayload,
  RuntimeConfirmRequest,
  ScreenId,
  ScreenStateMap,
  DictatorLiberatedBridge,
  SetupDoctorCategory,
  SetupLabScenarioId,
  SlashCommandDescriptor,
  SlashCommandExecutionResult,
  SoundCueId,
  TrayVisualState,
  VmAddonInstallProgress,
  VmSharedFolder,
  VmTtyExecResult,
} from './types';

const DEFAULT_MOCK_DESKTOP_SETTINGS: DesktopSettings = {
  hudOverlayEnabled: true,
  confirmOverlayEnabled: true,
  replyToastEnabled: true,
  trayPopoverEnabled: true,
  overlayTransparency: 'auto',
  overlaysAlwaysOnTop: true,
  graphicsAcceleration: 'auto',
  minimizeToTray: true,
  launchAtLogin: true,
};

const BOT_TOKEN_REGEX = /^\d{5,16}:[A-Za-z0-9_-]{30,64}$/;
const SECRET_NAME_REGEX = /^[A-Z0-9_]{1,64}$/;
const PAIRING_ALPHABET = '23456789ABCDEFGHJKLMNPQRSTUVWXYZ';

const PROVISIONING_STEPS = [
  'preflight',
  'base-manifest',
  'golden-base',
  'memory-pack',
  'toolbox-pack',
  'opencode-pack',
  'guardian-seal',
  'vsock-health',
  'ready',
] as const;

const ADDON_14_STAGES = [
  'waiting',
  'stopping',
  'preparing',
  'booting',
  'network',
  'installing',
  'env',
  'pip',
  'model',
  'service',
  'verifying',
  'snapshotting',
  'restarting',
  'done',
] as const;

function isSlowBotPreview(): boolean {
  return (
    typeof window !== 'undefined' &&
    new URLSearchParams(window.location.search).get('slowBot') === '1'
  );
}

const MOCK_BOT_AVATAR_SVG =
  'data:image/svg+xml;utf8,' +
  encodeURIComponent(
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><defs><linearGradient id="bg" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="#10b981"/><stop offset="100%" stop-color="#0ea5e9"/></linearGradient></defs><rect width="64" height="64" rx="32" fill="url(#bg)"/><rect x="17" y="21" width="30" height="24" rx="8" fill="#ffffff" fill-opacity="0.94"/><circle cx="26" cy="33" r="3.5" fill="#0f172a"/><circle cx="38" cy="33" r="3.5" fill="#0f172a"/><rect x="29" y="13" width="6" height="7" rx="3" fill="#ffffff" fill-opacity="0.94"/></svg>',
  );

const MOCK_ALEXEY_AVATAR_SVG =
  'data:image/svg+xml;utf8,' +
  encodeURIComponent(
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><defs><linearGradient id="ag" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="#f59e0b"/><stop offset="100%" stop-color="#ef4444"/></linearGradient></defs><rect width="64" height="64" rx="32" fill="url(#ag)"/><circle cx="32" cy="24" r="11" fill="#ffffff" fill-opacity="0.92"/><path d="M14 54c0-10 8-17 18-17s18 7 18 17" fill="#ffffff" fill-opacity="0.92"/></svg>',
  );

const MOCK_ELENA_AVATAR_SVG =
  'data:image/svg+xml;utf8,' +
  encodeURIComponent(
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><defs><linearGradient id="eg" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="#ec4899"/><stop offset="100%" stop-color="#8b5cf6"/></linearGradient></defs><rect width="64" height="64" rx="32" fill="url(#eg)"/><circle cx="32" cy="24" r="11" fill="#ffffff" fill-opacity="0.92"/><path d="M14 54c0-10 8-17 18-17s18 7 18 17" fill="#ffffff" fill-opacity="0.92"/></svg>',
  );

const MOCK_GROUP_AVATAR_SVG =
  'data:image/svg+xml;utf8,' +
  encodeURIComponent(
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><defs><linearGradient id="gg" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="#6366f1"/><stop offset="100%" stop-color="#14b8a6"/></linearGradient></defs><rect width="64" height="64" rx="32" fill="url(#gg)"/><circle cx="24" cy="26" r="8" fill="#ffffff" fill-opacity="0.92"/><circle cx="42" cy="28" r="7" fill="#ffffff" fill-opacity="0.78"/><path d="M10 52c0-8 6-13 14-13s14 5 14 13" fill="#ffffff" fill-opacity="0.92"/><path d="M34 52c0-6 4-10 10-10s10 4 10 10" fill="#ffffff" fill-opacity="0.78"/></svg>',
  );

function buildPairingCode(seed: number): string {
  let out = '';
  let x = (seed * 1103515245 + 12345) >>> 0;
  for (let i = 0; i < 8; i++) {
    x = (x * 1664525 + 1013904223) >>> 0;
    out += PAIRING_ALPHABET[x % PAIRING_ALPHABET.length] ?? 'K';
    if (i === 3) {
      out += '-';
    }
  }
  return out;
}

function buildDoctorCategories(snapshot?: Partial<AppSnapshot>): readonly SetupDoctorCategory[] {
  const paired = snapshot?.botFather?.pairingSeal === 'Paired';
  const vmReady = snapshot?.vm?.phase === 'Ready';
  const hasProvider = Boolean(snapshot?.models?.activeProviderId);

  return [
    {
      index: 1,
      title: 'Messaging transport readiness',
      status: paired ? 'done' : 'needs-human',
      detail: paired
        ? 'BotFatherTransport active; Telegram Desktop IPC marked N/A in v1'
        : 'Enter @BotFather token and complete 8-char DM pairing (Desktop IPC N/A in v1)',
    },
    {
      index: 2,
      title: 'Isolated VM provisioning state',
      status: vmReady ? 'done' : snapshot?.vm?.phase === 'Provisioning' ? 'in-progress' : 'tracked',
      detail: vmReady
        ? 'Debian 13 x86_64 guest ready on vsock :8080 / :8642'
        : 'Awaiting golden layer verification or background boot',
    },
    {
      index: 3,
      title: 'Network preflight (8 hosts)',
      status: 'done',
      detail: '8/8 hosts reachable; no split-tunnel bypass detected',
    },
    {
      index: 4,
      title: 'AI model provider credential',
      status: hasProvider ? 'done' : 'needs-human',
      detail: hasProvider
        ? 'Credential vaulted in OS Secret Vault; host proxy ready'
        : 'Human-only credential entry required (HTTP 403 to Setup Helper)',
    },
    {
      index: 5,
      title: 'Cryptographic pairing seal',
      status: paired ? 'done' : 'needs-human',
      detail: paired ? 'HMAC-SHA256 seal verified against vault key' : 'Awaiting owner DM confirmation',
    },
    {
      index: 6,
      title: 'Guest agent gateway & guardian',
      status: vmReady ? 'done' : 'tracked',
      detail: 'Startup surface integrity watch clean; cgroup guardian active',
    },
    {
      index: 7,
      title: 'Permissions & egress policy',
      status: 'tracked',
      detail: 'Standard sealed permissions v2 active',
    },
    {
      index: 8,
      title: 'OS Secret Vault non-interactive probe',
      status: 'done',
      detail: 'Secret Service / DPAPI unlocked',
    },
    {
      index: 9,
      title: 'Host Desktop accessibility & scripts',
      status: 'done',
      detail: '5 vetted host scripts sealed at 0600',
    },
    {
      index: 10,
      title: 'System-wide voice dictation',
      status: 'done',
      detail: '16 kHz mono capture + Whisper ready',
    },
    {
      index: 11,
      title: 'Plugins & Host MCP bridge',
      status: 'tracked',
      detail: '28 VM services + 5 host MCP presets indexed',
    },
    {
      index: 12,
      title: 'Memory & Deep Memory pgvector',
      status: 'done',
      detail: 'Local 400-item store + ONNX embeddings active',
    },
    {
      index: 13,
      title: 'App & agent signed updates',
      status: 'done',
      detail: 'Ed25519 + DSA-SHA1 appcast verification ready',
    },
    {
      index: 14,
      title: 'Open incidents & diagnostics',
      status: 'tracked',
      detail: '0 blocking incidents; redacted bundle exporter ready',
    },
  ];
}

export function createInitialSnapshot(): AppSnapshot {
  const base: AppSnapshot = {
    locale: 'en',
    themeMode: 'system',
    motionPreference: 'system',
    reducedMotion: false,
    activeScreen: 'screen-home',
    activeStates: {
      'screen-tray': 'running',
      'screen-home': 'step3-ready',
      'screen-chat': 'empty',
      'screen-dictation': 'ready',
      'screen-onboarding': 'step1',
      'screen-hud': 'listening',
      'screen-model': 'configured',
      'screen-computer': 'running-stats',
      'screen-plugins': 'install-progress',
      'screen-memory': 'saved-memories',
      'screen-messaging': 'bot-pairing',
      'screen-host-desktop': 'os-granted',
      'screen-secrets': 'stored-masked',
      'screen-updates': 'up-to-date',
      'screen-modals': 'host-confirm',
      'screen-flows': 'flow-pairing',
    },
    oobe: {
      showOnLaunch: false,
      completed: true,
      skipped: false,
    },
    trayVisualState: 'RunningActive',
    attentionAlert: null,
    presence: {
      launchAtLogin: true,
      trayModeOnly: false,
      keepRunningInTray: true,
      autoStartVm: true,
    },
    vm: {
      phase: 'Ready',
      uptimeSeconds: 8048,
      cpuCores: 2,
      maxHostCpus: 8,
      cpuLoadPercent: 28,
      loadAverage: 0.42,
      ramMb: 4096,
      ramUsedMb: 2252,
      maxHostRamMb: 16384,
      diskGb: 16,
      diskUsedGb: 6.5,
      diskAlertHigh: false,
      ballooningActive: false,
      vsock8080Healthy: true,
      vsock8642Healthy: true,
      pendingIdleRestart: false,
      processes: [
        {
          pid: 1422,
          command: 'python3 /opt/dictator-liberated/worker.py',
          cpuPercent: 4.1,
          rssMb: 214,
          cgroup: 'dictator-liberated-session-01.slice',
        },
        {
          pid: 1580,
          command: 'node /opt/dictator-liberated/mcp-bridge.mjs',
          cpuPercent: 1.4,
          rssMb: 96,
          cgroup: 'dictator-liberated-session-01.slice',
        },
      ],
      extraPackages: ['jq', 'poppler-utils', 'pandas'],
      consoleLines: [
        '$ systemctl status dictator-liberated-gateway',
        '● dictator-liberated-gateway.service - active (running) on vsock :8642',
      ],
      preResetSnapshots: [
        {
          slotId: 'prereset-1',
          label: 'Pre-Reset Copy #1 (Oldest preserved)',
          createdIso: '2026-11-30T10:15:00Z',
          expiresInHours: 48,
          sizeBytes: 4_509_715_660,
        },
        {
          slotId: 'prereset-2',
          label: 'Pre-Reset Copy #2',
          createdIso: '2026-12-03T14:20:00Z',
          expiresInHours: 120,
          sizeBytes: 5_153_960_755,
        },
        {
          slotId: 'prereset-3',
          label: 'Pre-Reset Copy #3 (Newest slot)',
          createdIso: '2026-12-05T09:00:00Z',
          expiresInHours: 165,
          sizeBytes: 5_476_083_302,
        },
      ],
      storage: {
        active: false,
        locationKind: 'local',
        path: '~/.local/share/dictator-liberated/vm',
        progressPercent: 100,
        usedBytes: 7_945_689_497,
        freeBytes: 120_903_322_828,
        sparseSupported: true,
        caseSensitive: true,
        unpluggedMissing: false,
        autoResumeArmed: false,
      },
      desktopInstalled: true,
      desktopTakeoverActive: false,
      desktopDetachedOpen: false,
      desktopWsBridgeUrl: null,
      activityLines: [
        '2026-12-05T10:02:11Z [PROXY] vsock:8080 POST /v1/chat/completions 200 (412ms)',
        '2026-12-05T10:02:14Z [GUARDIAN] cgroup sweep clean; 0 lingering processes',
        '2026-12-05T10:04:02Z [BOTFATHER] getUpdates 200 OK (long-poll 25s)',
      ],
    },
    provisioning: {
      active: false,
      paused: false,
      pausedStage: null,
      strategy: 'golden-fast-path',
      progressFraction: 1,
      currentStep: 9,
      totalSteps: 9,
      currentLabel: 'Ready',
      etaSeconds: 0,
      preflightHostsPassed: 8,
      preflightHostsTotal: 8,
      steps: PROVISIONING_STEPS.map((id, idx) => ({
        index: idx + 1,
        id,
        label: id.replace(/-/g, ' '),
        status: 'done',
      })),
    },
    models: {
      activeProviderId: 'normahub',
      primaryModelId: 'claude-sonnet-4-5',
      fastLaneModelId: null,
      autoFastLaneRouting: true,
      priorityProcessingSpeed: false,
      reasoningEffort: 'medium',
      vmInternetEnabled: true,
      autoApproveVmCommands: true,
      backgroundReportReview: true,
      dailyQuotaLimit: 500,
      dailyRequestsUsed: 90,
      autoCompactTokens: 250_000,
      backgroundMemoryHourUsed: 18,
      backgroundMemoryHourLimit: 240,
      oauthPending: false,
      oauthExpiresInSec: null,
      accounts: [
        {
          id: 'normahub',
          kind: 'normahub',
          displayName: 'Norma',
          connected: true,
          active: true,
          authMethod: 'api-key',
          baseUrl: 'https://api.normahub.cc/v1',
          maskedCredential: 'nr_hub_••••92a1',
        },
        {
          id: 'openrouter',
          kind: 'openrouter',
          displayName: 'OpenRouter',
          connected: true,
          active: false,
          authMethod: 'api-key',
          maskedCredential: 'sk-or-v1-••••92a1',
        },
        {
          id: 'anthropic',
          kind: 'anthropic',
          displayName: 'Anthropic',
          connected: false,
          active: false,
          authMethod: 'api-key',
        },
        {
          id: 'openai',
          kind: 'openai',
          displayName: 'OpenAI',
          connected: false,
          active: false,
          authMethod: 'api-key',
        },
        {
          id: 'xai',
          kind: 'xai',
          displayName: 'xAI',
          connected: false,
          active: false,
          authMethod: 'api-key',
        },
        {
          id: 'local-ollama',
          kind: 'local-ollama',
          displayName: 'Local Ollama',
          connected: false,
          active: false,
          authMethod: 'local-loopback',
          baseUrl: 'http://127.0.0.1:11434/v1',
          healthStatus: 'alt-port-detected',
          altDetectedPort: 1235,
          suggestedModels: ['llama3.3:70b', 'qwen2.5-coder:32b', 'mistral-small:24b'],
        },
        {
          id: 'custom-endpoint',
          kind: 'custom-endpoint',
          displayName: 'Custom OpenAI-Compatible Endpoint',
          connected: false,
          active: false,
          authMethod: 'custom-endpoint',
          protocol: 'auto',
        },
      ],
      availableModels: [
        {
          id: 'claude-sonnet-4-5',
          displayName: 'Claude Sonnet 4.5 (claude-sonnet-4-5)',
          providerId: 'normahub',
          providerLabel: 'Norma',
          tier: 'flagship',
          supportsReasoningEffort: true,
          contextWindow: 200_000,
          supportedEfforts: ['low', 'medium', 'high'],
          defaultEffort: 'high',
        },
        {
          id: 'gpt-5',
          displayName: 'GPT-5 Reasoning (gpt-5)',
          providerId: 'normahub',
          providerLabel: 'Norma',
          tier: 'reasoning',
          supportsReasoningEffort: true,
          contextWindow: 256_000,
          supportedEfforts: ['minimal', 'low', 'medium', 'high', 'extra-high'],
          defaultEffort: 'medium',
        },
        {
          id: 'anthropic/claude-haiku',
          displayName: 'Fast Routing Model (anthropic/claude-haiku)',
          providerId: 'openrouter',
          providerLabel: 'OpenRouter',
          tier: 'fast',
          supportsReasoningEffort: false,
          contextWindow: 200_000,
        },
        {
          id: 'llama3.3:70b',
          displayName: 'Local Ollama (llama3.3:70b)',
          providerId: 'local-ollama',
          providerLabel: 'Local',
          tier: 'local',
          supportsReasoningEffort: false,
          contextWindow: 128_000,
        },
      ],
      latestEval: {
        suiteName: 'default',
        passed: 24,
        total: 25,
        medianLatencyMs: 1600,
        timestampIso: '2026-12-05T08:30:00Z',
        failedCases: ['tool-retry-edge (assertion mismatch)'],
        passToFailRegressions: 0,
        latencyRegressions: 1,
        httpTtfbMs: 420,
        wsPooledTtfbMs: 195,
      },
    },
    botFather: {
      transportKind: 'BotFatherV1',
      v2TdlibSlotReason: 'Excluded in v1; BotFather transport active',
      enabled: true,
      tokenConfigured: true,
      maskedTokenPreview: '7182930412:••••••••••••••••••••••••••••••',
      pollingState: 'Polling',
      pairingSeal: 'Paired',
      pairingFingerprint: '9F2A:4C81:E01B:77D4',
      pairingCode: null,
      pairingCodeExpiresInSec: null,
      pairingFailuresTotal: 0,
      pairingBurned: false,
      pairedOwnerHandle: '@dictator_liberated_owner',
      pairedOwnerChatId: 90421881,
      conflict409Count3h: 0,
      lastConflictIso: null,
      webhookAutoReclaimed: false,
      botUsername: '@dictator_liberated_bot',
      canReadAllGroupMessages: false,
      lastError: null,
      ...{ botAvatarDataUrl: null as string | null },
    },
    mtproto: {
      supportedInCurrentPhase: true,
      authStep: 'disconnected',
      accountLabel: null,
      ...{ displayName: null as string | null, avatarDataUrl: null as string | null },
      qrLoginUrl: null,
      qrExpiresInSec: null,
      apiCredentialsConfigured: true,
      apiCredentialsSource: 'build-env',
      customApiIdOverride: null,
      hasCustomApiHashOverride: false,
      maskedPhoneHint: null,
      twoFactorHint: null,
      floodWaitSecondsRemaining: null,
      lastError: null,
      sessionVaultStorage: 'none',
      hybridModeActive: false,
      fastPathUnlocked: false,
      personalWatchUnlocked: false,
      aiToolsEnabled: true,
    },
    telegramPolicy: {
      schemaVersion: 2,
      agentInMessagingEnabled: true,
      fullAccessEnabled: false,
      maxMessagesPerRead: 30,
      readSearchRule: 'allow',
      sendMessageFileRule: 'confirm',
      savedMessagesRule: 'confirm',
      blockedChatIds: ['777000', '@spam_channel'],
      alwaysAllowedRules: [
        {
          id: 'aa-1',
          action: 'Send Message',
          targetLabel: 'Engineering Daily Digest',
          grantedIso: '2026-12-04T16:12:00Z',
        },
        {
          id: 'aa-2',
          action: 'Read Search',
          targetLabel: 'Release Notes Thread',
          grantedIso: '2026-12-05T07:45:00Z',
        },
      ],
      autoResponder: {
        enabled: false,
        contacts: [],
      },
      tamperDiff: null,
    },
    telegramActivity: [
      {
        id: 'act-1',
        timestampIso: '2026-12-05T10:04:12Z',
        calendarDay: '2026-12-05',
        action: 'Read messages',
        target: 'Telegram System Notifications',
        origin: 'agent',
        outcome: 'blocked',
        detail: 'Protected by privacy safety policy',
      },
      {
        id: 'act-2',
        timestampIso: '2026-12-05T09:41:08Z',
        calendarDay: '2026-12-05',
        action: 'Send message',
        target: 'Engineering Group',
        origin: 'sub-agent',
        outcome: 'declined',
        detail: 'Declined via BotFather inline keyboard',
      },
      {
        id: 'act-3',
        timestampIso: '2026-12-05T08:55:21Z',
        calendarDay: '2026-12-05',
        action: 'Send Review Card',
        target: '@dictator_liberated_owner',
        origin: 'owner',
        outcome: 'allowed',
        detail: 'BotFatherTransport Markdown chunk 1/1',
      },
    ],
    hostDesktop: {
      accessibilityGranted: true,
      scriptsMasterEnabled: true,
      vaultSaveError: null,
      scripts: [
        {
          id: 'show_notification',
          label: 'Show Notification',
          constraint: '',
          decision: 'allow',
        },
        {
          id: 'set_volume',
          label: 'Set Volume',
          constraint: '',
          decision: 'allow',
        },
        {
          id: 'create_note',
          label: 'Create Note',
          constraint: '',
          decision: 'confirm',
        },
        {
          id: 'todays_events',
          label: "Today's Events",
          constraint: '',
          decision: 'confirm',
        },
        {
          id: 'open_https_link',
          label: 'Open Link',
          constraint: '',
          decision: 'confirm',
        },
      ],
      rememberedAnswers: [
        {
          id: 'rem-1',
          decision: 'always-allow',
          actionTitle: "Today's Events script",
          scopeLabel: 'Calendar summary',
          savedIso: '2026-12-05T08:05:00Z',
        },
        {
          id: 'rem-2',
          decision: 'never-allow',
          actionTitle: 'Open Link',
          scopeLabel: 'untrusted.example',
          savedIso: '2026-12-02T13:15:00Z',
        },
      ],
      adapters: [
        {
          id: 'contacts-calendars',
          label: 'Contacts & Calendars (Native OS / CalDAV / CardDAV / Google)',
          description: 'Cross-platform · Re-verifies connection timestamp after user confirmation',
          requiredInCore: true,
          availableOnPlatform: true,
          connected: true,
        },
        {
          id: 'os-notes-reminders',
          label: 'OS-Native Notes & Reminders (Optional Platform Adapter)',
          description: 'Cleanly omitted on Linux/Windows hosts lacking a local OS Notes store',
          requiredInCore: false,
          availableOnPlatform: false,
          connected: false,
        },
        {
          id: 'ide-workspace-bridge',
          label: 'Host IDE Workspace Bridge (Optional Platform Adapter)',
          description: 'Queries active workspace path (60s timeout) when IDE MCP server exists',
          requiredInCore: false,
          availableOnPlatform: true,
          connected: false,
        },
      ],
    },
    secrets: {
      vaultUnlocked: true,
      pendingRequests: [],
      storedSecrets: [
        {
          name: 'GITHUB_TOKEN',
          maskedPreview: '••••••••••••••',
          exportToVm: true,
          updatedIso: '2026-12-04T18:22:00Z',
        },
      ],
    },
    plugins: {
      profiles: [
        { id: 'native-dev', label: 'Native App Dev', detectedOnHost: true },
        { id: 'web-dev', label: 'Web Dev', detectedOnHost: true },
        { id: 'backend-devops', label: 'Backend / DevOps', detectedOnHost: false },
        { id: 'designer', label: 'Designer', detectedOnHost: false },
        { id: 'writer', label: 'Writer / Marketing', detectedOnHost: false },
        { id: 'researcher', label: 'Researcher', detectedOnHost: false },
        { id: 'data-analytics', label: 'Data / Analytics', detectedOnHost: false },
        { id: 'founder', label: 'Founder', detectedOnHost: false },
        { id: 'everyday', label: 'Everyday', detectedOnHost: true },
      ],
      vmServices: [
        {
          id: 'github',
          name: 'GitHub',
          category: 'build-deploy',
          description: 'Device-code CLI login + repo/PR tools',
          installed: true,
          connected: true,
          authKind: 'cli-device',
        },
        {
          id: 'gmail',
          name: 'Gmail',
          category: 'productivity',
          description: 'Google OAuth 2.0 PKCE or IMAP/SMTP app password',
          installed: true,
          connected: false,
          authKind: 'oauth',
        },
        {
          id: 'flyio',
          name: 'Fly.io',
          category: 'build-deploy',
          description: 'Detached guest CLI login + app deploy',
          installed: false,
          connected: false,
          authKind: 'cli-device',
        },
        {
          id: 'railway',
          name: 'Railway',
          category: 'build-deploy',
          description: 'Detached guest CLI login + service logs',
          installed: false,
          connected: false,
          authKind: 'cli-device',
        },
      ],
      hostMcpServers: [
        {
          id: 'host-apps',
          name: 'Host Apps (agent-desktop UI tree)',
          preset: true,
          optionalAdapter: false,
          availableOnPlatform: true,
          connected: true,
          transport: 'stdio',
          advertisedToolsCount: 12,
          lastError: null,
          rules: [
            { id: 'snapshot', label: 'UI Snapshot / Find (Read)', kind: 'read', decision: 'allow' },
            {
              id: 'interact',
              label: 'Click / Type / Window Resize (Interact)',
              kind: 'interact',
              decision: 'confirm',
            },
          ],
        },
        {
          id: 'files-mcp',
          name: 'Files (MCP filesystem server)',
          preset: true,
          optionalAdapter: false,
          availableOnPlatform: true,
          connected: false,
          transport: 'stdio',
          advertisedToolsCount: 8,
          lastError: null,
          rules: [
            { id: 'read-dir', label: 'Read / List files', kind: 'read', decision: 'allow' },
            { id: 'write-file', label: 'Write / Delete files', kind: 'interact', decision: 'confirm' },
          ],
        },
        {
          id: 'playwright-mcp',
          name: 'Browser (Playwright MCP)',
          preset: true,
          optionalAdapter: false,
          availableOnPlatform: true,
          connected: true,
          transport: 'stdio',
          advertisedToolsCount: 15,
          lastError: null,
          rules: [
            { id: 'navigate', label: 'Navigate & Snapshot', kind: 'read', decision: 'allow' },
            { id: 'submit', label: 'Form Submit & Click', kind: 'interact', decision: 'confirm' },
          ],
        },
        {
          id: 'blender-mcp',
          name: 'Blender (uvx blender-mcp)',
          preset: true,
          optionalAdapter: false,
          availableOnPlatform: true,
          connected: false,
          transport: 'stdio',
          advertisedToolsCount: 10,
          lastError: null,
          rules: [],
        },
        {
          id: 'ide-bridge-mcp',
          name: 'Host IDE Workspace Bridge (Optional Adapter)',
          preset: true,
          optionalAdapter: true,
          availableOnPlatform: false,
          connected: false,
          transport: 'stdio',
          advertisedToolsCount: 0,
          lastError: null,
          rules: [],
        },
      ],
      vmAddons: [
        {
          id: 'toolbox',
          name: 'Toolbox (Python + Git + CLI)',
          sizeLabel: '~180 MB',
          installed: true,
          required: true,
          failureAttempts: 0,
          backoffNote: null,
          outdatedBaseImage: false,
        },
        {
          id: 'deep-memory',
          name: 'Deep Memory (Qdrant + Embeddings)',
          sizeLabel: '~240 MB',
          installed: true,
          required: true,
          failureAttempts: 0,
          backoffNote: null,
          outdatedBaseImage: false,
        },
        {
          id: 'whisper',
          name: 'Whisper ASR',
          sizeLabel: '~250 MB',
          installed: true,
          failureAttempts: 0,
          backoffNote: null,
          outdatedBaseImage: false,
        },
        {
          id: 'desktop',
          name: 'Guest Desktop (XFCE4 + Chromium)',
          sizeLabel: '~700 MB',
          installed: true,
          failureAttempts: 0,
          backoffNote: null,
          outdatedBaseImage: false,
        },
      ],
      activeInstall: null,
      claudeCode: {
        installed: true,
        signedIn: true,
        version: '1.0.24',
        enabled: true,
        perTaskConfirmation: true,
        allowShellCommands: false,
        modelOverride: 'default',
        allowedFolders: ['/home/user/projects/webapp'],
        activeJobLabel: 'Refactor auth middleware',
        activeJobStep: 'Step 7/40 · Running unit test suite (3h max cap)',
      },
      v2DesignLaneNote:
        'Telegram Desktop Client UI Design Lane is deferred to v2; local declarative Review/Table widget preview is active in v1.',
      phoneCallerId: '+15550109988',
      phonePreCallConfirm: true,
      phoneDailyLimit: 10,
      phoneConcurrentLimit: 2,
    },
    memory: {
      deepMemoryInstalled: true,
      deepMemoryEnabled: true,
      deepMemoryFactsCount: 142,
      deepMemoryObservationsCount: 38,
      deepMemoryPendingSync: 0,
      deepMemoryLastSyncLabel: '4m ago',
      learnFromMessagingUsage: true,
      usageEvents30dCount: 412,
      lastDailyReflectionLabel: '14h ago',
      clearGeneration: 1,
      savedMemories: [
        {
          id: 'mem-1',
          kind: 'Profile',
          content: 'Prefers concise engineering summaries without emojis',
          source: 'Daily reflection',
          ageLabel: '2d ago',
          uses: 11,
        },
        {
          id: 'mem-2',
          kind: 'Routine',
          content: 'Morning triage of Engineering chat at 09:00 local time',
          source: 'User command',
          ageLabel: '5d ago',
          uses: 7,
        },
      ],
      lessonsAndRecipes: [
        {
          id: 'les-1',
          kind: 'fix',
          title: 'Calendar: List Events — Pass explicit timezone offset in RFC 3339',
          detail: 'Helpful: 4 · Harmful: 0 · Auto-purged on parameter schema hash drift',
          helpfulCount: 4,
          harmfulCount: 0,
          status: 'active',
        },
        {
          id: 'les-2',
          kind: 'pitfall',
          title: 'Mail: Search Messages — Avoid unquoted colons in subject filter',
          detail: 'Seen 2x · Retired for 90d if harmful > helpful (>=2)',
          helpfulCount: 1,
          harmfulCount: 0,
          status: 'ready',
        },
        {
          id: 'les-3',
          kind: 'recipe',
          title: '"morning unread digest" -> 2-step read-only bridge sequence',
          detail: 'Overlap >= 0.60 · 30d lifetime',
          helpfulCount: 6,
          harmfulCount: 0,
          status: 'active',
        },
      ],
      lastRecallQuery: 'What calendar constraints did we agree on?',
      lastRecallAnswer: 'Avoid scheduling meetings before 10:00 UTC on Tuesdays (0.42s · fast).',
    },
    dictation: {
      enabled: true,
      onboardingComplete: true,
      onboardingStep: 'step5',
      microphoneStatus: 'granted',
      accessibilityStatus: 'granted',
      speechPermissionStatus: 'optional',
      shortcut: {
        key: 'Alt',
        modifiers: ['Alt'],
        side: 'Either',
        isModifierOnly: true,
      },
      shortcutMode: 'HoldOrDoubleTap',
      cancelKey: 'Escape',
      tapOrHoldEnabled: true,
      speechEngine: 'vm-whisper',
      languagePreference: 'auto',
      whisperModel: 'small',
      downloadedWhisperModels: ['small'],
      activeWhisperModel: 'small',
      whisperLanguagePacks: ['ru', 'en'],
      whisperInstalled: true,
      aiCleanupEnabled: false,
      avoidBluetoothMic: true,
      micWarmMode: 'cold',
      inputDeviceId: 'auto-builtin',
      soundEffectsEnabled: true,
      soundVolume: 50,
      muteOtherAudio: false,
      hudPosition: 'bottom',
      hudSnapPosition: 'bottom-center',
      hudPlacement: 'bottom',
      processingStyle: 'Flow',
      voiceShortcutTarget: 'chat',
      liveTypingEnabled: true,
      restoreClipboard: true,
      copyOnlyMode: false,
      tapWatchdogInterrupted: false,
      hudPreviewPhase: 'listening',
      hudPreviewRms: 0.48,
      hudPreviewCommitted: 'Please send the quarterly summary to',
      hudPreviewVolatile: 'the engineering channel',
      hudPreviewNoticeKind: null,
      practiceHint: 'success',
      practiceTranscript: 'Hello, this is a live dictation test.',
    },
    updates: {
      appVersion: '2.4.0',
      appBuild: 1042,
      gitCommit: '8f3a12b',
      buildDate: '2026-12-05',
      hostOsLabel: 'Linux x86_64 (Audio Ready)',
      agentVersion: 'v1.9.4',
      agentChannel: 'stable',
      agentUpdateAvailable: null,
      appUpdateAvailable: null,
      appUpdateBuild: null,
      downloadProgressPercent: null,
      verifyingSignatures: false,
      stagedReadyToRestart: false,
      nightlyAutoAgentUpdate: true,
      autoInstallAppUpdates: true,
      lastCheckedLabel: '12m ago',
      lastRollbackBlamedTag: null,
    },
    incidents: [],
    activeConfirmation: {
      id: 'confirm-101',
      title: 'Confirm Agent Action',
      toolLabel: 'Action: Host Script — Open Link',
      callerOrigin: 'Direct Chat',
      detailBody:
        'https://docs.example.org/release-notes?tag=v2.4.1\n' +
        'Request origin: BotFather owner DM\n' +
        'Policy rule: open_https_link = confirm\n' +
        'Connection revision: rev-42 (re-verified under SingleWinnerLock before execution)',
      allowRememberCheckbox: true,
      dualChannelActive: true,
      botWinnerState: 'active',
      winnerOutcome: 'pending',
      botTokenHex: 'a4f9c2810b73e1549d2a6c8e0f1b3472',
    },
    cliOAuth: {
      active: true,
      providerLabel: 'GitHub CLI',
      oneTimeCode: 'WD4F-92KL',
      verificationUrl: 'https://github.com/login/device',
      pollElapsedSec: 12,
    },
    setupDoctor: [],
    setupLabSpeed: 1,
    setupLabScenario: 'ready-healthy',
    unsavedApiKeyDraft: '',
    lastDiagnosticsExportPath: null,
    desktopSettings: DEFAULT_MOCK_DESKTOP_SETTINGS,
  };

  return {
    ...base,
    setupDoctor: buildDoctorCategories(base),
  };
}

/**
 * Rich standalone browser-preview snapshot with connected multi-provider routing
 * (including a pre-seeded Custom Gateway endpoint), connected Personal Telegram
 * Account with AI tools enabled, and screen-chat active by default.
 */
export function createMockPreviewSnapshot(): AppSnapshot {
  const base = createInitialSnapshot();
  const previewAccounts: readonly ProviderAccount[] = [
    {
      id: 'normahub',
      kind: 'normahub',
      displayName: 'Norma',
      connected: true,
      active: true,
      authMethod: 'api-key',
      baseUrl: 'https://api.normahub.cc/v1',
      maskedCredential: 'nr_hub_••••92a1',
    },
    {
      id: 'openrouter',
      kind: 'openrouter',
      displayName: 'OpenRouter',
      connected: true,
      active: false,
      authMethod: 'api-key',
      maskedCredential: 'sk-or-v1-••••92a1',
    },
    {
      id: 'openai',
      kind: 'openai',
      displayName: 'OpenAI',
      connected: true,
      active: false,
      authMethod: 'api-key',
      maskedCredential: 'sk-proj-••••71f2',
    },
    {
      id: 'anthropic',
      kind: 'anthropic',
      displayName: 'Anthropic',
      connected: true,
      active: false,
      authMethod: 'api-key',
      maskedCredential: 'sk-ant-••••30c9',
    },
    {
      id: 'local-ollama',
      kind: 'local-ollama',
      displayName: 'Local Ollama',
      connected: true,
      active: false,
      authMethod: 'local-loopback',
      baseUrl: 'http://127.0.0.1:11434/v1',
      healthStatus: 'healthy',
      suggestedModels: ['llama3.3:70b', 'qwen2.5-coder:32b'],
    },
    {
      id: 'custom-endpoint',
      kind: 'custom-endpoint',
      displayName: 'Custom Gateway',
      connected: true,
      active: false,
      authMethod: 'custom-endpoint',
      baseUrl: 'https://api.custom-gateway.cc/v1',
      protocol: 'chat-completions',
      maskedCredential: 'sk-cust-••••4a1f',
      suggestedModels: ['deepseek-v4.1-flash'],
    },
    {
      id: 'xai',
      kind: 'xai',
      displayName: 'xAI',
      connected: false,
      active: false,
      authMethod: 'api-key',
    },
  ];
  const previewModels: readonly ModelDescriptor[] = [
    {
      id: 'anthropic/claude-sonnet',
      displayName: 'Claude Sonnet 4.5 (OpenRouter)',
      providerId: 'openrouter',
      providerLabel: 'OpenRouter',
      tier: 'flagship',
      supportsReasoningEffort: true,
      contextWindow: 200_000,
      supportedEfforts: ['none', 'low', 'medium', 'high', 'max'],
      defaultEffort: 'medium',
    },
    {
      id: 'anthropic/claude-haiku',
      displayName: 'Claude Haiku 4.5 (OpenRouter)',
      providerId: 'openrouter',
      providerLabel: 'OpenRouter',
      tier: 'fast',
      supportsReasoningEffort: false,
      contextWindow: 200_000,
    },
    {
      id: 'gpt-5.4',
      displayName: 'GPT-5.4 (OpenAI)',
      providerId: 'openai',
      providerLabel: 'OpenAI',
      tier: 'reasoning',
      supportsReasoningEffort: true,
      contextWindow: 256_000,
      supportedEfforts: ['low', 'medium', 'high', 'extra-high'],
      defaultEffort: 'medium',
    },
    {
      id: 'claude-opus-4-5',
      displayName: 'Claude Opus 4.5 (Anthropic)',
      providerId: 'anthropic',
      providerLabel: 'Anthropic',
      tier: 'reasoning',
      supportsReasoningEffort: true,
      contextWindow: 200_000,
      supportedEfforts: ['low', 'medium', 'high', 'max'],
      defaultEffort: 'high',
    },
    {
      id: 'llama3.3:70b',
      displayName: 'Llama 3.3 70B (Local Ollama)',
      providerId: 'local-ollama',
      providerLabel: 'Local Ollama',
      tier: 'local',
      supportsReasoningEffort: false,
      contextWindow: 128_000,
    },
    {
      id: 'deepseek-v4.1-flash',
      displayName: 'deepseek-v4.1-flash (Custom Gateway)',
      providerId: 'custom-endpoint',
      providerLabel: 'Custom Gateway',
      tier: 'flagship',
      supportsReasoningEffort: true,
      contextWindow: 128_000,
      supportedEfforts: ['low', 'medium', 'high'],
      defaultEffort: 'medium',
    },
  ];
  const next: AppSnapshot = {
    ...base,
    activeScreen: 'screen-chat',
    activeStates: {
      ...base.activeStates,
      'screen-chat': 'active',
    },
    models: {
      ...base.models,
      accounts: previewAccounts,
      availableModels: previewModels,
    },
    mtproto: {
      ...base.mtproto,
      authStep: 'connected',
      accountLabel: '+1 •••• 4821 · @dictator_liberated_personal',
      displayName: 'Personal Owner',
      sessionVaultStorage: 'host-secret-vault',
      hybridModeActive: true,
      fastPathUnlocked: true,
      personalWatchUnlocked: true,
      aiToolsEnabled: true,
    },
  };
  return {
    ...next,
    setupDoctor: buildDoctorCategories(next),
  };
}

function deriveTrayAndAttention(snap: AppSnapshot): {
  trayVisualState: TrayVisualState;
  attentionAlert: AttentionAlert | null;
} {
  // 4-Level Attention Priority (SPEC.md & Wireframe Screen 01)
  const firstPendingSecret = snap.secrets.pendingRequests[0];
  if (firstPendingSecret) {
    return {
      trayVisualState: 'AttentionDot',
      attentionAlert: {
        priority: 1,
        code: 'pending-secret-request',
        title: `Secret requested: ${firstPendingSecret.secretName}`,
        detail: firstPendingSecret.reason,
        targetScreen: 'screen-secrets',
        targetState: 'agent-requested',
      },
    };
  }

  if (!snap.botFather.tokenConfigured || snap.botFather.lastError || snap.botFather.conflict409Count3h > 0) {
    return {
      trayVisualState: 'AttentionDot',
      attentionAlert: {
        priority: 2,
        code: 'telegram-transport-issue',
        title: snap.botFather.conflict409Count3h > 0
          ? 'BotFather 409 Polling Conflict'
          : 'BotFather Transport Needs Attention',
        detail: snap.botFather.lastError ?? 'Check token, polling status, or owner pairing.',
        targetScreen: 'screen-messaging',
        targetState: snap.botFather.tokenConfigured ? 'bot-pairing' : 'bot-disabled-token',
      },
    };
  }

  if (!snap.models.activeProviderId) {
    return {
      trayVisualState: 'AttentionDot',
      attentionAlert: {
        priority: 3,
        code: 'provider-signed-out',
        title: 'No AI Model Provider Connected',
        detail: 'Configure an API key, ChatGPT OAuth, or local model server.',
        targetScreen: 'screen-model',
        targetState: 'unconfigured',
      },
    };
  }

  if (snap.vm.phase === 'Failed' || snap.incidents.some((i) => !i.resolved)) {
    return {
      trayVisualState: 'FailedError',
      attentionAlert: {
        priority: 4,
        code: 'vm-failed-or-incident',
        title: 'VM Failed or Unresolved Incident',
        detail: snap.incidents[0]?.detail ?? 'Inspect VM incidents and diagnostics.',
        targetScreen: 'screen-home',
        targetState: 'error-recovery',
      },
    };
  }

  if (snap.updates.stagedReadyToRestart) {
    return { trayVisualState: 'UpdateHop', attentionAlert: null };
  }
  if (snap.vm.phase === 'Starting' || snap.vm.phase === 'Provisioning') {
    return { trayVisualState: 'StartingOrbit', attentionAlert: null };
  }
  if (snap.vm.phase === 'Stopped' || snap.vm.phase === 'NotProvisioned') {
    return { trayVisualState: 'StoppedDimmed', attentionAlert: null };
  }
  return { trayVisualState: 'RunningActive', attentionAlert: null };
}

export class MockDictatorLiberatedBridge implements DictatorLiberatedBridge {
  public readonly mode = 'browser-preview' as const;
  private snapshot: AppSnapshot;
  private listeners = new Map<BridgeEventName, Set<(payload: unknown) => void>>();
  private micLevelListeners = new Set<
    (sample: {
      readonly level: number;
      readonly peak: number;
      readonly dbfs: number;
      readonly speaking: boolean;
      readonly device: string;
    }) => void
  >();
  private micMonitorTimer: ReturnType<typeof setInterval> | null = null;
  private micMonitorTick = 0;
  private micActiveDevice = 'auto-builtin';
  private lastMicSample: {
    readonly level: number;
    readonly peak: number;
    readonly dbfs: number;
    readonly speaking: boolean;
    readonly device: string;
  } | null = null;
  private systemShortcutBound = true;
  private pendingRuntimeConfirm: RuntimeConfirmRequest | null = null;
  private chatStreamListeners = new Set<(event: HermesChatStreamEvent) => void>();
  private chatUpdatedListeners = new Set<
    (event: { readonly conversationId: string; readonly channel?: string }) => void
  >();
  private chatQueueListeners = new Set<(event: HermesChatQueueUpdatedEvent) => void>();
  private chatStreamTimers = new Map<string, ReturnType<typeof setInterval>>();
  private chatPendingQueues = new Map<
    string,
    Array<{
      readonly id: string;
      readonly conversationId: string;
      readonly prompt: string;
      readonly attachments: readonly HermesChatAttachmentInput[];
      readonly source: 'voice' | 'chat';
      readonly createdAtMs: number;
    }>
  >();
  private lastLiveInsertText: boolean | undefined = undefined;
  private previewAudioCtx: AudioContext | null = null;
  private ttyCwd = '/home/dictator-liberated';
  private ttyEnv = new Map<string, string>();
  private chatConversations: Map<
    string,
    { summary: HermesConversationSummary; messages: HermesChatMessage[]; customTitle?: boolean }
  > = new Map([
    [
      'conv-desktop-1',
      {
        summary: {
          id: 'conv-desktop-1',
          title: 'Workspace Summary & Tasks',
          channel: 'desktop',
          createdAtMs: 1764926100000,
          updatedAtMs: 1764926160000,
          messageCount: 4,
          lastMessagePreview: 'Your virtual computer and model proxy are ready.',
          model: 'anthropic/claude-sonnet',
          providerId: 'openrouter',
          titleAutoGenerated: true,
          contextUsage: {
            usedTokens: 4820,
            promptTokens: 3410,
            completionTokens: 1410,
            contextWindow: 200_000,
            remainingTokens: 195_180,
            estimated: false,
          },
        },
        messages: [
          {
            id: 'msg-d-1',
            role: 'user',
            content: 'Summarize today’s status, inspect Cargo.toml, and fetch the latest release notes.',
            createdAtMs: 1764926100000,
            status: 'complete',
            attachments: [
              {
                id: 'att-demo-spec',
                name: 'workspace-notes.md',
                mimeType: 'text/markdown',
                sizeBytes: 2480,
                kind: 'file',
              },
              {
                id: 'att-demo-img',
                name: 'architecture-diagram.svg',
                mimeType: 'image/svg+xml',
                sizeBytes: 1840,
                kind: 'image',
                previewDataUrl:
                  'data:image/svg+xml;utf8,<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><rect width="120" height="80" fill="%2318181b"/><circle cx="60" cy="40" r="22" fill="%238b5cf6"/></svg>',
              },
            ],
          },
          {
            id: 'msg-d-2',
            role: 'assistant',
            content:
              'Your virtual computer and model proxy are ready. I checked `Cargo.toml`, searched memory for recent preferences, and fetched the latest release summary — no blocking incidents were found.',
            createdAtMs: 1764926160000,
            model: 'anthropic/claude-sonnet',
            status: 'complete',
            toolInvocations: [
              {
                id: 'tool-d-1',
                toolName: 'read_file',
                displayName: 'Read File',
                source: 'standard',
                mcpServer: null,
                status: 'completed',
                startedAtMs: 1764926110000,
                finishedAtMs: 1764926112000,
                summary: 'Read Cargo.toml (42 lines)',
              },
              {
                id: 'tool-d-2',
                toolName: 'memory_search',
                displayName: 'Memory Search',
                source: 'dictator_liberated_mcp',
                mcpServer: 'dictator_liberated_host_bridge',
                status: 'completed',
                startedAtMs: 1764926115000,
                finishedAtMs: 1764926118000,
                summary: 'Matched 2 saved preferences',
              },
              {
                id: 'tool-d-3',
                toolName: 'web_fetch',
                displayName: 'Web Fetch',
                source: 'dictator_liberated_mcp',
                mcpServer: 'dictator_liberated_host_bridge',
                status: 'completed',
                startedAtMs: 1764926120000,
                finishedAtMs: 1764926120800,
                summary: 'Fetched page',
              },
              {
                id: 'tool-d-4',
                toolName: 'telegram_list_dialogs',
                displayName: 'Telegram Chats',
                source: 'dictator_liberated_mcp',
                mcpServer: 'dictator_liberated_host_bridge',
                status: 'completed',
                startedAtMs: 1764926121000,
                finishedAtMs: 1764926121800,
                summary: 'Returned 100 items',
              },
              {
                id: 'tool-d-5',
                toolName: 'telegram_read_messages',
                displayName: 'Read Telegram',
                source: 'dictator_liberated_mcp',
                mcpServer: 'dictator_liberated_host_bridge',
                status: 'completed',
                startedAtMs: 1764926122000,
                finishedAtMs: 1764926122400,
                summary: 'Returned 10 items',
              },
              {
                id: 'tool-d-6',
                toolName: 'telegram_read_messages',
                displayName: 'Read Telegram',
                source: 'dictator_liberated_mcp',
                mcpServer: 'dictator_liberated_host_bridge',
                status: 'completed',
                startedAtMs: 1764926122600,
                finishedAtMs: 1764926122900,
                summary: 'Returned 10 items',
              },
              {
                id: 'tool-d-7',
                toolName: 'telegram_read_messages',
                displayName: 'Read Telegram',
                source: 'dictator_liberated_mcp',
                mcpServer: 'dictator_liberated_host_bridge',
                status: 'completed',
                startedAtMs: 1764926123100,
                finishedAtMs: 1764926123600,
                summary: 'Returned 12 items',
              },
              {
                id: 'tool-d-8',
                toolName: 'telegram_read_messages',
                displayName: 'Read Telegram',
                source: 'dictator_liberated_mcp',
                mcpServer: 'dictator_liberated_host_bridge',
                status: 'completed',
                startedAtMs: 1764926123800,
                finishedAtMs: 1764926124200,
                summary: 'Returned 10 items',
              },
              {
                id: 'tool-d-9',
                toolName: 'telegram_list_contacts',
                displayName: 'Telegram Contacts',
                source: 'dictator_liberated_mcp',
                mcpServer: 'dictator_liberated_host_bridge',
                status: 'completed',
                startedAtMs: 1764926124400,
                finishedAtMs: 1764926124900,
                summary: 'Returned 24 items',
              },
              {
                id: 'tool-d-10',
                toolName: 'web_search',
                displayName: 'Web Search',
                source: 'dictator_liberated_mcp',
                mcpServer: 'dictator_liberated_host_bridge',
                status: 'completed',
                startedAtMs: 1764926125100,
                finishedAtMs: 1764926126200,
                summary: 'Found 6 results',
              },
              {
                id: 'tool-d-11',
                toolName: 'bash',
                displayName: 'Terminal',
                source: 'standard',
                mcpServer: null,
                status: 'completed',
                startedAtMs: 1764926126400,
                finishedAtMs: 1764926127300,
                summary: 'git status --short',
              },
              {
                id: 'tool-d-12',
                toolName: 'edit_file',
                displayName: 'Edit File',
                source: 'standard',
                mcpServer: null,
                status: 'completed',
                startedAtMs: 1764926127500,
                finishedAtMs: 1764926127700,
                summary:
                  '+++ src/auth.rs\n@@ -14,5 +14,7 @@\n-    let timeout = Duration::from_secs(5);\n-    verify_token(token)\n+    let timeout = Duration::from_secs(15);\n+    if token.is_empty() {\n+        return Err(AuthError::MissingToken);\n+    }\n+    verify_token_with_timeout(token, timeout)',
              },
              {
                id: 'tool-d-13',
                toolName: 'memory_save',
                displayName: 'Save Memory',
                source: 'dictator_liberated_mcp',
                mcpServer: 'dictator_liberated_host_bridge',
                status: 'completed',
                startedAtMs: 1764926127900,
                finishedAtMs: 1764926128200,
                summary: 'Saved to memory',
              },
              {
                id: 'tool-d-14',
                toolName: 'telegram_read_messages',
                displayName: 'Read Telegram',
                source: 'dictator_liberated_mcp',
                mcpServer: 'dictator_liberated_host_bridge',
                status: 'completed',
                startedAtMs: 1764926128400,
                finishedAtMs: 1764926128800,
                summary: 'Returned 8 items',
              },
              {
                id: 'tool-d-15',
                toolName: 'telegram_send_message',
                displayName: 'Send Telegram',
                source: 'dictator_liberated_mcp',
                mcpServer: 'dictator_liberated_host_bridge',
                status: 'completed',
                startedAtMs: 1764926129000,
                finishedAtMs: 1764926129600,
                summary: 'Message sent',
              },
            ],
          },
          {
            id: 'msg-d-compact-done',
            role: 'assistant',
            content: '',
            createdAtMs: 1764926180000,
            model: 'claude-sonnet-4-5',
            status: 'complete',
            toolInvocations: [
              {
                id: 'compact-preview-done-en',
                toolName: 'context_compact',
                displayName: 'Context compacted',
                source: 'standard',
                mcpServer: null,
                status: 'completed',
                startedAtMs: 1764926176000,
                finishedAtMs: 1764926180000,
                summary: 'saved 56.9k tokens',
              },
            ],
          },
          {
            id: 'msg-d-compact-running',
            role: 'assistant',
            content: '',
            createdAtMs: 1764926190000,
            model: 'claude-sonnet-4-5',
            status: 'complete',
            toolInvocations: [
              {
                id: 'compact-preview-running-en',
                toolName: 'context_compact',
                displayName: 'Compacting context',
                source: 'standard',
                mcpServer: null,
                status: 'running',
                startedAtMs: 1764926188000,
                summary: 'Compacting context...',
              },
            ],
          },
        ],
      },
    ],
    [
      'conv-ru-1',
      {
        summary: {
          id: 'conv-ru-1',
          title: 'Обзор проекта и задачи в Telegram',
          channel: 'desktop',
          createdAtMs: 1764925000000,
          updatedAtMs: 1764925300000,
          messageCount: 4,
          lastMessagePreview: 'Собрал список активных задач и проверил статус ВМ.',
          model: 'anthropic/claude-sonnet',
          providerId: 'openrouter',
          titleAutoGenerated: true,
          contextUsage: {
            usedTokens: 6150,
            promptTokens: 4200,
            completionTokens: 1950,
            contextWindow: 200_000,
            remainingTokens: 193_850,
            estimated: false,
          },
        },
        messages: [
          {
            id: 'msg-ru-1',
            role: 'user',
            content: 'Проверь непрочитанные диалоги в Telegram и статус сборочных тестов в ВМ.',
            createdAtMs: 1764925000000,
            status: 'complete',
          },
          {
            id: 'msg-ru-2',
            role: 'assistant',
            content:
              'Собрал список активных задач и проверил статус ВМ: два непрочитанных обсуждения по релизу в Telegram, а тесты в рабочей директории прошли без ошибок.',
            createdAtMs: 1764925300000,
            model: 'anthropic/claude-sonnet',
            status: 'complete',
            toolInvocations: [
              {
                id: 'tool-ru-1',
                toolName: 'telegram_list_dialogs',
                displayName: 'Telegram Chats',
                source: 'dictator_liberated_mcp',
                mcpServer: 'dictator_liberated_host_bridge',
                status: 'completed',
                startedAtMs: 1764925050000,
                finishedAtMs: 1764925050800,
                summary: 'Returned 100 items',
              },
              {
                id: 'tool-ru-2',
                toolName: 'telegram_read_messages',
                displayName: 'Read Telegram',
                source: 'dictator_liberated_mcp',
                mcpServer: 'dictator_liberated_host_bridge',
                status: 'completed',
                startedAtMs: 1764925051000,
                finishedAtMs: 1764925051400,
                summary: 'Returned 10 items',
              },
              {
                id: 'tool-ru-3',
                toolName: 'telegram_read_messages',
                displayName: 'Read Telegram',
                source: 'dictator_liberated_mcp',
                mcpServer: 'dictator_liberated_host_bridge',
                status: 'completed',
                startedAtMs: 1764925051600,
                finishedAtMs: 1764925051900,
                summary: 'Returned 10 items',
              },
              {
                id: 'tool-ru-4',
                toolName: 'telegram_read_messages',
                displayName: 'Read Telegram',
                source: 'dictator_liberated_mcp',
                mcpServer: 'dictator_liberated_host_bridge',
                status: 'completed',
                startedAtMs: 1764925052100,
                finishedAtMs: 1764925052600,
                summary: 'Returned 12 items',
              },
              {
                id: 'tool-ru-5',
                toolName: 'telegram_read_messages',
                displayName: 'Read Telegram',
                source: 'dictator_liberated_mcp',
                mcpServer: 'dictator_liberated_host_bridge',
                status: 'completed',
                startedAtMs: 1764925052800,
                finishedAtMs: 1764925053200,
                summary: 'Returned 10 items',
              },
              {
                id: 'tool-ru-6',
                toolName: 'telegram_read_messages',
                displayName: 'Read Telegram',
                source: 'dictator_liberated_mcp',
                mcpServer: 'dictator_liberated_host_bridge',
                status: 'completed',
                startedAtMs: 1764925053400,
                finishedAtMs: 1764925053800,
                summary: 'Returned 15 items',
              },
              {
                id: 'tool-ru-7',
                toolName: 'telegram_list_contacts',
                displayName: 'Telegram Contacts',
                source: 'dictator_liberated_mcp',
                mcpServer: 'dictator_liberated_host_bridge',
                status: 'completed',
                startedAtMs: 1764925054000,
                finishedAtMs: 1764925054500,
                summary: 'Returned 32 items',
              },
              {
                id: 'tool-ru-8',
                toolName: 'telegram_get_saved_messages',
                displayName: 'Saved Messages',
                source: 'dictator_liberated_mcp',
                mcpServer: 'dictator_liberated_host_bridge',
                status: 'completed',
                startedAtMs: 1764925054700,
                finishedAtMs: 1764925055000,
                summary: 'Returned 6 items',
              },
              {
                id: 'tool-ru-9',
                toolName: 'memory_search',
                displayName: 'Search Memory',
                source: 'dictator_liberated_mcp',
                mcpServer: 'dictator_liberated_host_bridge',
                status: 'completed',
                startedAtMs: 1764925055200,
                finishedAtMs: 1764925055600,
                summary: 'Found 4 results',
              },
              {
                id: 'tool-ru-10',
                toolName: 'web_search',
                displayName: 'Web Search',
                source: 'dictator_liberated_mcp',
                mcpServer: 'dictator_liberated_host_bridge',
                status: 'completed',
                startedAtMs: 1764925055800,
                finishedAtMs: 1764925056900,
                summary: 'Found 8 results',
              },
              {
                id: 'tool-ru-11',
                toolName: 'web_fetch',
                displayName: 'Web Fetch',
                source: 'dictator_liberated_mcp',
                mcpServer: 'dictator_liberated_host_bridge',
                status: 'completed',
                startedAtMs: 1764925057100,
                finishedAtMs: 1764925057800,
                summary: 'Fetched page',
              },
              {
                id: 'tool-ru-12',
                toolName: 'bash',
                displayName: 'Terminal',
                source: 'standard',
                mcpServer: null,
                status: 'completed',
                startedAtMs: 1764925058000,
                finishedAtMs: 1764925059400,
                summary: 'pnpm test — exit 0',
              },
              {
                id: 'tool-ru-13',
                toolName: 'edit_file',
                displayName: 'Edit File',
                source: 'standard',
                mcpServer: null,
                status: 'completed',
                startedAtMs: 1764925059600,
                finishedAtMs: 1764925059900,
                summary:
                  '+++ src/auth.rs\n@@ -14,5 +14,7 @@\n-    let timeout = Duration::from_secs(5);\n-    verify_token(token)\n+    let timeout = Duration::from_secs(15);\n+    if token.is_empty() {\n+        return Err(AuthError::MissingToken);\n+    }\n+    verify_token_with_timeout(token, timeout)',
              },
              {
                id: 'tool-ru-14',
                toolName: 'memory_save',
                displayName: 'Save Memory',
                source: 'dictator_liberated_mcp',
                mcpServer: 'dictator_liberated_host_bridge',
                status: 'completed',
                startedAtMs: 1764925060100,
                finishedAtMs: 1764925060400,
                summary: 'Saved to memory',
              },
              {
                id: 'tool-ru-15',
                toolName: 'telegram_send_message',
                displayName: 'Send Telegram',
                source: 'dictator_liberated_mcp',
                mcpServer: 'dictator_liberated_host_bridge',
                status: 'completed',
                startedAtMs: 1764925060600,
                finishedAtMs: 1764925061100,
                summary: 'Message sent',
              },
            ],
          },
          {
            id: 'msg-ru-compact-done',
            role: 'assistant',
            content: '',
            createdAtMs: 1764925320000,
            model: 'claude-sonnet-4-5',
            status: 'complete',
            toolInvocations: [
              {
                id: 'compact-preview-done-ru',
                toolName: 'context_compact',
                displayName: 'Context compacted',
                source: 'standard',
                mcpServer: null,
                status: 'completed',
                startedAtMs: 1764925316000,
                finishedAtMs: 1764925320000,
                summary: 'saved 56.9k tokens',
              },
            ],
          },
          {
            id: 'msg-ru-compact-running',
            role: 'assistant',
            content: '',
            createdAtMs: 1764925330000,
            model: 'claude-sonnet-4-5',
            status: 'complete',
            toolInvocations: [
              {
                id: 'compact-preview-running-ru',
                toolName: 'context_compact',
                displayName: 'Compacting context',
                source: 'standard',
                mcpServer: null,
                status: 'running',
                startedAtMs: 1764925328000,
                summary: 'Compacting context...',
              },
            ],
          },
        ],
      },
    ],
    [
      'conv-tg-1',
      {
        summary: {
          id: 'conv-tg-1',
          title: 'Late night check-in',
          channel: 'telegram',
          createdAtMs: 1764924000000,
          updatedAtMs: 1764924120000,
          messageCount: 6,
          lastMessagePreview:
            'Alex Rivera (@alex_demo) wrote saying they are awake and the staging build passed.',
          model: 'anthropic/claude-sonnet',
          providerId: 'openrouter',
          titleAutoGenerated: true,
          peerChatId: 1000420001,
          peerDisplayName: 'Alex Rivera',
          peerUsername: '@alex_demo',
          peerAvatarDataUrl:
            'data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCA2NCA2NCI+PGRlZnM+PGxpbmVhckdyYWRpZW50IGlkPSJnIiB4MT0iMCIgeTE9IjAiIHgyPSIxIiB5Mj0iMSI+PHN0b3Agb2Zmc2V0PSIwJSIgc3RvcC1jb2xvcj0iIzM4YmRmOCIvPjxzdG9wIG9mZnNldD0iMTAwJSIgc3RvcC1jb2xvcj0iIzYzNjZmMSIvPjwvbGluZWFyR3JhZGllbnQ+PC9kZWZzPjxyZWN0IHdpZHRoPSI2NCIgaGVpZ2h0PSI2NCIgcng9IjMyIiBmaWxsPSJ1cmwoI2cpIi8+PGNpcmNsZSBjeD0iMzIiIGN5PSIyNCIgcj0iMTEiIGZpbGw9IiNmZmYiIGZpbGwtb3BhY2l0eT0iMC45MiIvPjxwYXRoIGQ9Ik0xNCA1NGMwLTEwIDgtMTcgMTgtMTdzMTggNyAxOCAxNyIgZmlsbD0iI2ZmZiIgZmlsbC1vcGFjaXR5PSIwLjkyIi8+PC9zdmc+',
          contextUsage: {
            usedTokens: 4820,
            promptTokens: 3410,
            completionTokens: 1410,
            contextWindow: 200_000,
            remainingTokens: 195_180,
            estimated: false,
          },
        },
        messages: [
          {
            id: 'msg-t-1',
            role: 'user',
            content:
              "Hey, are you responding for Jordan? Tell them I'm still awake if they want to hop on.",
            createdAtMs: 1764924000000,
            status: 'complete',
            senderName: 'Alex Rivera',
            senderUsername: '@alex_demo',
            senderAvatarDataUrl:
              'data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCA2NCA2NCI+PGRlZnM+PGxpbmVhckdyYWRpZW50IGlkPSJnIiB4MT0iMCIgeTE9IjAiIHgyPSIxIiB5Mj0iMSI+PHN0b3Agb2Zmc2V0PSIwJSIgc3RvcC1jb2xvcj0iIzM4YmRmOCIvPjxzdG9wIG9mZnNldD0iMTAwJSIgc3RvcC1jb2xvcj0iIzYzNjZmMSIvPjwvbGluZWFyR3JhZGllbnQ+PC9kZWZzPjxyZWN0IHdpZHRoPSI2NCIgaGVpZ2h0PSI2NCIgcng9IjMyIiBmaWxsPSJ1cmwoI2cpIi8+PGNpcmNsZSBjeD0iMzIiIGN5PSIyNCIgcj0iMTEiIGZpbGw9IiNmZmYiIGZpbGwtb3BhY2l0eT0iMC45MiIvPjxwYXRoIGQ9Ik0xNCA1NGMwLTEwIDgtMTcgMTgtMTdzMTggNyAxOCAxNyIgZmlsbD0iI2ZmZiIgZmlsbC1vcGFjaXR5PSIwLjkyIi8+PC9zdmc+',
            senderIsExternal: true,
          },
          {
            id: 'msg-t-2',
            role: 'assistant',
            content:
              "Hi Alex! I'm Jordan's AI assistant — Jordan is away right now. I won't access private files or run actions on their behalf, but I've saved a note on their computer so they'll see your message as soon as they're back.",
            createdAtMs: 1764924030000,
            model: 'anthropic/claude-sonnet',
            status: 'complete',
            toolInvocations: [
              {
                id: 'tool-tg-note-1',
                toolName: 'host_create_note',
                displayName: 'Create Note',
                source: 'dictator_liberated_mcp',
                mcpServer: 'dictator_liberated_host_bridge',
                status: 'completed',
                startedAtMs: 1764924020000,
                finishedAtMs: 1764924025000,
                summary: 'Note saved: ~/.local/share/dictator-liberated/notes/note-demo.md',
              },
            ],
          },
          {
            id: 'msg-t-3',
            role: 'user',
            content: 'Awesome, thanks! Let them know the staging build passed too.',
            createdAtMs: 1764924060000,
            status: 'complete',
            senderName: 'Alex Rivera',
            senderUsername: '@alex_demo',
            senderAvatarDataUrl:
              'data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCA2NCA2NCI+PGRlZnM+PGxpbmVhckdyYWRpZW50IGlkPSJnIiB4MT0iMCIgeTE9IjAiIHgyPSIxIiB5Mj0iMSI+PHN0b3Agb2Zmc2V0PSIwJSIgc3RvcC1jb2xvcj0iIzM4YmRmOCIvPjxzdG9wIG9mZnNldD0iMTAwJSIgc3RvcC1jb2xvcj0iIzYzNjZmMSIvPjwvbGluZWFyR3JhZGllbnQ+PC9kZWZzPjxyZWN0IHdpZHRoPSI2NCIgaGVpZ2h0PSI2NCIgcng9IjMyIiBmaWxsPSJ1cmwoI2cpIi8+PGNpcmNsZSBjeD0iMzIiIGN5PSIyNCIgcj0iMTEiIGZpbGw9IiNmZmYiIGZpbGwtb3BhY2l0eT0iMC45MiIvPjxwYXRoIGQ9Ik0xNCA1NGMwLTEwIDgtMTcgMTgtMTdzMTggNyAxOCAxNyIgZmlsbD0iI2ZmZiIgZmlsbC1vcGFjaXR5PSIwLjkyIi8+PC9zdmc+',
            senderIsExternal: true,
          },
          {
            id: 'msg-t-4',
            role: 'assistant',
            content: 'Got it — added that to the note for Jordan.',
            createdAtMs: 1764924080000,
            model: 'anthropic/claude-sonnet',
            status: 'complete',
          },
          {
            id: 'msg-t-5',
            role: 'user',
            content: 'Summarize what Alex sent while I was away.',
            createdAtMs: 1764924100000,
            status: 'complete',
            senderIsExternal: false,
          },
          {
            id: 'msg-t-6',
            role: 'assistant',
            content:
              'Alex Rivera (@alex_demo) wrote saying they are awake and the staging build passed. Saved to `~/.local/share/dictator-liberated/notes/note-demo.md`.',
            createdAtMs: 1764924120000,
            model: 'anthropic/claude-sonnet',
            status: 'complete',
          },
        ],
      },
    ],
    [
      'conv-tg-bot-dm',
      {
        summary: {
          id: 'conv-tg-bot-dm',
          title: 'Alexey',
          channel: 'telegram',
          createdAtMs: 1764923200000,
          updatedAtMs: 1764923500000,
          messageCount: 2,
          lastMessagePreview: 'Checked the deploy logs — all green on staging.',
          model: 'anthropic/claude-sonnet',
          providerId: 'openrouter',
          titleAutoGenerated: true,
          peerChatId: 1000420002,
          peerDisplayName: 'Alexey',
          peerUsername: '@alexey_dev',
          peerAvatarDataUrl: MOCK_ALEXEY_AVATAR_SVG,
          botUsername: '@denejni_bratishka_bot',
          botAvatarDataUrl: MOCK_BOT_AVATAR_SVG,
          peerIsGroup: false,
        },
        messages: [
          {
            id: 'msg-bot-dm-1',
            role: 'user',
            content: 'Can you check if the latest staging deploy finished cleanly?',
            createdAtMs: 1764923200000,
            status: 'complete',
            senderName: 'Alexey',
            senderUsername: '@alexey_dev',
            senderAvatarDataUrl: MOCK_ALEXEY_AVATAR_SVG,
            senderIsExternal: true,
          },
          {
            id: 'msg-bot-dm-2',
            role: 'assistant',
            content: 'Checked the deploy logs — all green on staging.',
            createdAtMs: 1764923500000,
            model: 'anthropic/claude-sonnet',
            status: 'complete',
          },
        ],
      },
    ],
    [
      'conv-tg-bot-group',
      {
        summary: {
          id: 'conv-tg-bot-group',
          title: 'Dev Team Chat',
          channel: 'telegram',
          createdAtMs: 1764922100000,
          updatedAtMs: 1764922500000,
          messageCount: 4,
          lastMessagePreview: 'Release checklist updated and posted to the team thread.',
          model: 'anthropic/claude-sonnet',
          providerId: 'openrouter',
          titleAutoGenerated: true,
          peerChatId: -1001928374655,
          peerDisplayName: 'Dev Team Chat',
          peerAvatarDataUrl: MOCK_GROUP_AVATAR_SVG,
          botUsername: '@denejni_bratishka_bot',
          botAvatarDataUrl: MOCK_BOT_AVATAR_SVG,
          peerIsGroup: true,
        },
        messages: [
          {
            id: 'msg-bot-grp-1',
            role: 'user',
            content: '@denejni_bratishka_bot summarize what is left before v0.9 cuts.',
            createdAtMs: 1764922100000,
            status: 'complete',
            senderName: 'Alexey',
            senderUsername: '@alexey_dev',
            senderAvatarDataUrl: MOCK_ALEXEY_AVATAR_SVG,
            senderIsExternal: true,
          },
          {
            id: 'msg-bot-grp-2',
            role: 'user',
            content: 'Also include the QA smoke results from this morning.',
            createdAtMs: 1764922250000,
            status: 'complete',
            senderName: 'Elena',
            senderUsername: '@elena_qa',
            senderAvatarDataUrl: MOCK_ELENA_AVATAR_SVG,
            senderIsExternal: true,
          },
          {
            id: 'msg-bot-grp-3',
            role: 'user',
            content: 'Infra metrics look steady — staging rollout is green on my side.',
            createdAtMs: 1764922380000,
            status: 'complete',
            senderName: 'Dmitry',
            senderUsername: '@dmitry_ops',
            senderAvatarDataUrl: null,
            senderIsExternal: true,
          },
          {
            id: 'msg-bot-grp-4',
            role: 'assistant',
            content: 'Release checklist updated and posted to the team thread.',
            createdAtMs: 1764922500000,
            model: 'anthropic/claude-sonnet',
            status: 'complete',
          },
        ],
      },
    ],
  ]);

  private replyToastPreview: ReplyToastPayload | null = {
    conversationId: 'conv-desktop-1',
    title: 'Dictator',
    preview: 'Completed workspace summary and verified tests.',
    model: 'claude-sonnet-4-5',
    timestampMs: Date.now(),
  };

  constructor(initial?: AppSnapshot) {
    let snap = initial ?? createInitialSnapshot();
    if (typeof window !== 'undefined' && typeof window.location?.search === 'string') {
      const params = new URLSearchParams(window.location.search);
      const localeParam = params.get('locale');
      if (localeParam === 'ru' || localeParam === 'en' || localeParam === 'uk' || localeParam === 'es' || localeParam === 'it' || localeParam === 'fa') {
        snap = { ...snap, locale: localeParam };
      }
      if (params.get('whisperMissing') === '1') {
        snap = {
          ...snap,
          plugins: {
            ...snap.plugins,
            vmAddons: snap.plugins.vmAddons.map((addon) =>
              addon.id === 'whisper'
                ? { ...addon, installed: false }
                : addon,
            ),
          },
          dictation: {
            ...snap.dictation,
            whisperInstalled: false,
            downloadedWhisperModels: [],
            activeWhisperModel: null,
          },
        };
      }
      if (params.get('mtprotoStep') === 'error') {
        snap = {
          ...snap,
          mtproto: {
            ...snap.mtproto,
            authStep: 'error',
            accountLabel: null,
            displayName: null,
            sessionVaultStorage: 'none',
            hybridModeActive: false,
            fastPathUnlocked: false,
            personalWatchUnlocked: false,
            lastError:
              'Cannot reach Telegram servers (connection timed out). Check your network, VPN, or proxy settings and try again.',
          },
        };
      }
    }
    this.snapshot = snap;
  }

  private emit<K extends BridgeEventName>(event: K, payload: BridgeEventMap[K]): void {
    const set = this.listeners.get(event);
    if (!set) return;
    for (const fn of set) {
      fn(payload);
    }
  }

  private commit(updater: (prev: AppSnapshot) => AppSnapshot): AppSnapshot {
    const updated = updater(this.snapshot);
    const derived = deriveTrayAndAttention(updated);
    const mtprotoConnected = updated.mtproto.authStep === 'connected';
    const botActive = updated.botFather.enabled && updated.botFather.pairingSeal === 'Paired';
    const normalizedMtproto = {
      ...updated.mtproto,
      hybridModeActive: mtprotoConnected && botActive,
      fastPathUnlocked: mtprotoConnected,
      personalWatchUnlocked: mtprotoConnected,
    };
    const nextSnapshotInput: AppSnapshot = {
      ...updated,
      mtproto: normalizedMtproto,
    };
    const next: AppSnapshot = {
      ...nextSnapshotInput,
      trayVisualState: derived.trayVisualState,
      attentionAlert: derived.attentionAlert,
      setupDoctor: buildDoctorCategories(nextSnapshotInput),
    };
    this.snapshot = next;
    this.emit('app://snapshot-updated', next);
    return next;
  }

  private toast(text: string, tone: 'info' | 'success' | 'warning' | 'error' = 'info'): void {
    this.emit('ui://toast', {
      id: `toast-${Date.now()}`,
      text,
      tone,
    });
  }

  public async getSnapshot(): Promise<AppSnapshot> {
    return Promise.resolve(this.snapshot);
  }

  public subscribe<K extends BridgeEventName>(
    event: K,
    handler: (payload: BridgeEventMap[K]) => void,
  ): () => void {
    const set = this.listeners.get(event) ?? new Set<(payload: unknown) => void>();
    const wrapped = handler as (payload: unknown) => void;
    set.add(wrapped);
    this.listeners.set(event, set);
    return () => {
      set.delete(wrapped);
    };
  }

  public async navigate<K extends ScreenId>(screen: K, state?: ScreenStateMap[K]): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => {
        // Security invariant: Leaving Model screen immediately clears any unsaved API key draft
        const leavingModel = prev.activeScreen === 'screen-model' && screen !== 'screen-model';
        const nextStates = state
          ? { ...prev.activeStates, [screen]: state }
          : prev.activeStates;
        return {
          ...prev,
          activeScreen: screen,
          activeStates: nextStates,
          unsavedApiKeyDraft: leavingModel ? '' : prev.unsavedApiKeyDraft,
        };
      }),
    );
  }

  public async setScreenState<K extends ScreenId>(
    screen: K,
    state: ScreenStateMap[K],
  ): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        activeStates: { ...prev.activeStates, [screen]: state },
      })),
    );
  }

  public async setLocale(locale: AppSnapshot['locale']): Promise<AppSnapshot> {
    const next = this.commit((prev) => ({ ...prev, locale }));
    this.emit('system://appearance-changed', { locale });
    return Promise.resolve(next);
  }

  public async setThemeMode(themeMode: AppSnapshot['themeMode']): Promise<AppSnapshot> {
    const next = this.commit((prev) => ({ ...prev, themeMode }));
    this.emit('system://appearance-changed', { themeMode });
    return Promise.resolve(next);
  }

  public async setMotionPreference(
    motionPreference: AppSnapshot['motionPreference'],
  ): Promise<AppSnapshot> {
    const reducedMotion = motionPreference === 'reduce';
    const next = this.commit((prev) => ({ ...prev, motionPreference, reducedMotion }));
    this.emit('system://appearance-changed', { reducedMotion });
    return Promise.resolve(next);
  }

  public async setPresencePrefs(prefs: Partial<AppSnapshot['presence']>): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        presence: { ...prev.presence, ...prefs },
        desktopSettings: {
          ...(prev.desktopSettings ?? DEFAULT_MOCK_DESKTOP_SETTINGS),
          launchAtLogin: prefs.launchAtLogin ?? (prev.desktopSettings ?? DEFAULT_MOCK_DESKTOP_SETTINGS).launchAtLogin,
        },
      })),
    );
  }

  public async setDesktopSettings(patch: Partial<DesktopSettings>): Promise<AppSnapshot> {
    const next = this.commit((prev) => {
      const current = prev.desktopSettings ?? DEFAULT_MOCK_DESKTOP_SETTINGS;
      const merged: DesktopSettings = { ...current, ...patch };
      return {
        ...prev,
        desktopSettings: merged,
        presence: {
          ...prev.presence,
          launchAtLogin: merged.launchAtLogin,
          keepRunningInTray: merged.minimizeToTray,
        },
      };
    });
    this.toast('Desktop settings saved', 'success');
    return Promise.resolve(next);
  }

  public async quitApp(): Promise<void> {
    this.toast('Quit Dictator requested', 'info');
    return Promise.resolve();
  }

  public async openExternalUrl(url: string): Promise<void> {
    this.toast(`Opened ${url}`, 'info');
    return Promise.resolve();
  }

  public async revealInFileManager(path: string): Promise<void> {
    this.toast(`Revealed ${path}`, 'info');
    return Promise.resolve();
  }

  public async startProvisioning(): Promise<AppSnapshot> {
    const next = this.commit((prev) => ({
      ...prev,
      vm: { ...prev.vm, phase: 'Provisioning' },
      provisioning: {
        active: true,
        paused: false,
        pausedStage: null,
        strategy: 'golden-fast-path',
        progressFraction: 0.64,
        currentStep: 5,
        totalSteps: 9,
        currentLabel: 'toolbox-pack (verified SHA-256)',
        etaSeconds: 102,
        preflightHostsPassed: 8,
        preflightHostsTotal: 8,
        steps: PROVISIONING_STEPS.map((id, idx) => ({
          index: idx + 1,
          id,
          label: id.replace(/-/g, ' '),
          status: idx < 4 ? 'done' : idx === 4 ? 'active' : 'pending',
        })),
      },
      activeStates: { ...prev.activeStates, 'screen-home': 'step2-pairing' },
    }));
    this.emit('vm://provisioning-progress', next.provisioning);
    return Promise.resolve(next);
  }

  public async pauseWorkspaceSetup(): Promise<AppSnapshot> {
    const next = this.commit((prev) => {
      const stage: 'provisioning' | 'starting' | 'installing-plugin' =
        prev.plugins.activeInstall !== null || prev.vm.phase === 'InstallingPlugin'
          ? 'installing-plugin'
          : prev.vm.phase === 'Starting'
            ? 'starting'
            : 'provisioning';
      const steps = prev.provisioning.steps.map((st) =>
        st.status === 'active' ? { ...st, status: 'paused' as const } : st,
      );
      return {
        ...prev,
        vm: {
          ...prev.vm,
          phase: prev.vm.phase === 'Failed' ? 'Stopped' : prev.vm.phase,
        },
        provisioning: {
          ...prev.provisioning,
          active: false,
          paused: true,
          pausedStage: stage,
          currentLabel: 'Workspace setup paused (progress saved)',
          steps,
        },
      };
    });
    this.emit('vm://provisioning-progress', next.provisioning);
    this.toast('Workspace setup paused (progress saved)', 'info');
    return Promise.resolve(next);
  }

  public async resumeWorkspaceSetup(): Promise<AppSnapshot> {
    const next = this.commit((prev) => {
      const stage = prev.provisioning.pausedStage ?? 'provisioning';
      const steps = prev.provisioning.steps.map((st) =>
        st.status === 'paused' ? { ...st, status: 'active' as const } : st,
      );
      return {
        ...prev,
        provisioning: {
          ...prev.provisioning,
          active: prev.vm.phase === 'Provisioning',
          paused: false,
          pausedStage: null,
          currentLabel:
            stage === 'starting'
              ? 'Resuming VM boot…'
              : stage === 'installing-plugin'
                ? 'Resuming Whisper plugin install…'
                : 'Resuming workspace provisioning…',
          steps,
        },
      };
    });
    this.emit('vm://provisioning-progress', next.provisioning);
    this.toast('Resumed workspace setup', 'success');
    return Promise.resolve(next);
  }

  public async startVm(): Promise<AppSnapshot> {
    const next = this.commit((prev) => ({
      ...prev,
      vm: {
        ...prev.vm,
        phase: 'Ready',
        vsock8080Healthy: true,
        vsock8642Healthy: true,
        pendingIdleRestart: false,
      },
      activeStates: { ...prev.activeStates, 'screen-tray': 'running' },
    }));
    this.emit('vm://stats-updated', next.vm);
    this.toast('Isolated VM started cleanly', 'success');
    return Promise.resolve(next);
  }

  public async stopVm(): Promise<AppSnapshot> {
    const next = this.commit((prev) => ({
      ...prev,
      vm: {
        ...prev.vm,
        phase: 'Stopped',
        uptimeSeconds: 0,
        desktopTakeoverActive: false,
      },
      activeStates: { ...prev.activeStates, 'screen-tray': 'stopped' },
    }));
    this.emit('vm://stats-updated', next.vm);
    this.toast('VM stopped', 'info');
    return Promise.resolve(next);
  }

  public async restartVm(): Promise<AppSnapshot> {
    const next = this.commit((prev) => ({
      ...prev,
      vm: {
        ...prev.vm,
        phase: 'Ready',
        uptimeSeconds: 3,
        pendingIdleRestart: false,
      },
    }));
    this.emit('vm://stats-updated', next.vm);
    this.toast('VM restarted', 'success');
    return Promise.resolve(next);
  }

  public async resetVmDisk(): Promise<AppSnapshot> {
    const next = this.commit((prev) => {
      const existing = prev.vm.preResetSnapshots.slice(0, 2);
      const created = {
        slotId: `prereset-${Date.now()}`,
        label: `Pre-Reset Copy #${existing.length + 1} (Latest)`,
        createdIso: new Date().toISOString(),
        expiresInHours: 168,
        sizeBytes: 5_200_000_000,
      };
      return {
        ...prev,
        vm: {
          ...prev.vm,
          preResetSnapshots: [...existing, created],
          diskUsedGb: 3.1,
        },
      };
    });
    this.toast('Working disk rotated to 7-day pre-reset snapshot', 'success');
    return Promise.resolve(next);
  }

  public async removeVm(): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        vm: { ...prev.vm, phase: 'NotProvisioned', uptimeSeconds: 0, desktopTakeoverActive: false },
      })),
    );
  }

  public async setVmResources(patch: {
    cpuCores?: number;
    ramMb?: number;
    addDiskGb?: number;
  }): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => {
        const cpuCores = Math.max(1, Math.min(prev.vm.maxHostCpus - 1, patch.cpuCores ?? prev.vm.cpuCores));
        const ramMb = Math.max(
          2048,
          Math.min(Math.floor(prev.vm.maxHostRamMb * 0.75), patch.ramMb ?? prev.vm.ramMb),
        );
        const diskGb = Math.min(512, prev.vm.diskGb + Math.max(0, patch.addDiskGb ?? 0));
        return {
          ...prev,
          vm: { ...prev.vm, cpuCores, ramMb, diskGb, pendingIdleRestart: true },
        };
      }),
    );
  }

  public async pickVmSharedFolder(): Promise<string | null> {
    return Promise.resolve('/home/user/projects/my-app');
  }

  public async addVmSharedFolder(input: {
    hostPath: string;
    name?: string;
    readOnly?: boolean;
  }): Promise<AppSnapshot> {
    const trimmed = input.hostPath.trim();
    const base = (input.name?.trim() || trimmed.split(/[\\/]/).filter(Boolean).pop() || 'shared')
      .toLowerCase()
      .replace(/[^a-z0-9._-]+/g, '-')
      .replace(/^-+|-+$/g, '') || 'shared';
    return Promise.resolve(
      this.commit((prev) => {
        const existing = prev.vm.sharedFolders ?? [];
        const nextFolder: VmSharedFolder = {
          id: `sh-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
          name: base,
          hostPath: trimmed,
          guestPath: `/home/dictator-liberated/shared/${base}`,
          readOnly: Boolean(input.readOnly),
          mounted: false,
          pendingRestart: prev.vm.phase === 'Ready',
        };
        return {
          ...prev,
          vm: {
            ...prev.vm,
            sharedFolders: [...existing, nextFolder],
            sharedFoldersPendingRestart: prev.vm.phase === 'Ready',
          },
        };
      }),
    );
  }

  public async updateVmSharedFolder(id: string, readOnly: boolean): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => {
        const existing = prev.vm.sharedFolders ?? [];
        return {
          ...prev,
          vm: {
            ...prev.vm,
            sharedFolders: existing.map((f) =>
              f.id === id ? { ...f, readOnly, pendingRestart: prev.vm.phase === 'Ready' } : f,
            ),
            sharedFoldersPendingRestart: prev.vm.phase === 'Ready',
          },
        };
      }),
    );
  }

  public async removeVmSharedFolder(id: string): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => {
        const existing = prev.vm.sharedFolders ?? [];
        return {
          ...prev,
          vm: {
            ...prev.vm,
            sharedFolders: existing.filter((f) => f.id !== id),
            sharedFoldersPendingRestart: prev.vm.phase === 'Ready',
          },
        };
      }),
    );
  }

  public async execVmConsole(command: string): Promise<AppSnapshot> {
    const trimmed = command.trim();
    if (!trimmed) return Promise.resolve(this.snapshot);
    const out =
      trimmed === 'uname -a'
        ? 'Linux dictator-liberated-guest 6.12.0-amd64 #1 SMP PREEMPT_DYNAMIC x86_64 GNU/Linux'
        : trimmed === 'df -h'
          ? '/dev/vda1       16G  6.5G  9.5G  41% /'
          : trimmed === 'free -m'
            ? 'Mem:           4096        2252        1844'
            : `[exec] ${trimmed} -> exit 0`;
    const next = this.commit((prev) => ({
      ...prev,
      vm: {
        ...prev.vm,
        consoleLines: [...prev.vm.consoleLines, `$ ${trimmed}`, out].slice(-200),
      },
    }));
    this.emit('vm://console-line', { line: out });
    return Promise.resolve(next);
  }

  private getTtyEnvValue(key: string): string {
    if (this.ttyEnv.has(key)) return this.ttyEnv.get(key) ?? '';
    switch (key) {
      case 'USER':
      case 'LOGNAME':
        return 'dictator-liberated';
      case 'HOME':
        return '/home/dictator-liberated';
      case 'PWD':
        return this.ttyCwd;
      case 'SHELL':
        return '/bin/bash';
      case 'HERMES_GATEWAY':
        return 'http://127.0.0.1:8642';
      default:
        return '';
    }
  }

  private expandTtyVars(raw: string): string {
    return raw.replace(
      /\$\{([A-Za-z_][A-Za-z0-9_]*)\}|\$([A-Za-z_][A-Za-z0-9_]*)/g,
      (_match, braced: string | undefined, plain: string | undefined) => {
        const key = braced ?? plain ?? '';
        return this.getTtyEnvValue(key);
      },
    );
  }

  public async vmTtyExec(command: string, cwd?: string): Promise<VmTtyExecResult> {
    if (cwd && cwd.trim().startsWith('/')) {
      this.ttyCwd = cwd.trim();
    }
    if (this.snapshot.vm.phase !== 'Ready') {
      return Promise.resolve({
        stdout: '',
        stderr: 'Virtual Computer is not running. Start the VM to use the dictator-liberated shell.',
        exitCode: 1,
        cwd: this.ttyCwd,
        user: 'dictator-liberated',
      });
    }
    const trimmed = command.trim();
    if (!trimmed) {
      return Promise.resolve({
        stdout: '',
        stderr: '',
        exitCode: 0,
        cwd: this.ttyCwd,
        user: 'dictator-liberated',
      });
    }
    if (trimmed === 'whoami') {
      return Promise.resolve({ stdout: 'dictator-liberated\n', stderr: '', exitCode: 0, cwd: this.ttyCwd, user: 'dictator-liberated' });
    }
    if (trimmed === 'id') {
      return Promise.resolve({
        stdout: 'uid=1000(dictator-liberated) gid=1000(dictator-liberated) groups=1000(dictator-liberated)\n',
        stderr: '',
        exitCode: 0,
        cwd: this.ttyCwd,
        user: 'dictator-liberated',
      });
    }
    if (trimmed === 'pwd') {
      return Promise.resolve({ stdout: `${this.ttyCwd}\n`, stderr: '', exitCode: 0, cwd: this.ttyCwd, user: 'dictator-liberated' });
    }
    if (trimmed === 'export' || trimmed === 'export -p') {
      const merged = new Map<string, string>([
        ['USER', 'dictator-liberated'],
        ['HOME', '/home/dictator-liberated'],
        ['PWD', this.ttyCwd],
        ['SHELL', '/bin/bash'],
        ['HERMES_GATEWAY', 'http://127.0.0.1:8642'],
      ]);
      for (const [k, v] of this.ttyEnv.entries()) {
        merged.set(k, v);
      }
      const stdout = Array.from(merged.entries())
        .map(([k, v]) => `declare -x ${k}="${v.replace(/"/g, '\\"')}"`)
        .join('\n')
        .concat('\n');
      return Promise.resolve({ stdout, stderr: '', exitCode: 0, cwd: this.ttyCwd, user: 'dictator-liberated' });
    }
    if (trimmed.startsWith('export ')) {
      const rest = trimmed.slice(7).trim();
      const assignRegex = /([A-Za-z_][A-Za-z0-9_]*)=(?:"([^"]*)"|'([^']*)'|(\S*))/g;
      let match: RegExpExecArray | null;
      let matchedAny = false;
      while ((match = assignRegex.exec(rest)) !== null) {
        matchedAny = true;
        const key = match[1] ?? '';
        const val =
          match[3] !== undefined
            ? match[3]
            : this.expandTtyVars(match[2] ?? match[4] ?? '');
        if (key) {
          this.ttyEnv.set(key, val);
        }
      }
      if (!matchedAny) {
        return Promise.resolve({
          stdout: '',
          stderr: `bash: export: \`${rest}': not a valid identifier\n`,
          exitCode: 1,
          cwd: this.ttyCwd,
          user: 'dictator-liberated',
        });
      }
      return Promise.resolve({ stdout: '', stderr: '', exitCode: 0, cwd: this.ttyCwd, user: 'dictator-liberated' });
    }
    if (trimmed.startsWith('unset ')) {
      const keys = trimmed.slice(6).trim().split(/\s+/).filter(Boolean);
      for (const key of keys) {
        this.ttyEnv.delete(key);
      }
      return Promise.resolve({ stdout: '', stderr: '', exitCode: 0, cwd: this.ttyCwd, user: 'dictator-liberated' });
    }
    if (trimmed === 'cd' || trimmed.startsWith('cd ')) {
      const rawArg = trimmed.slice(2).trim();
      const arg = this.expandTtyVars(rawArg);
      if (!arg || arg === '~') {
        this.ttyCwd = '/home/dictator-liberated';
      } else if (arg === '..') {
        const parts = this.ttyCwd.split('/').filter(Boolean);
        parts.pop();
        this.ttyCwd = '/' + parts.join('/');
      } else if (arg.startsWith('/')) {
        this.ttyCwd = arg.replace(/\/+$/, '') || '/';
      } else if (arg.startsWith('~/')) {
        this.ttyCwd = `/home/dictator-liberated/${arg.slice(2).replace(/\/+$/, '')}`;
      } else {
        this.ttyCwd = `${this.ttyCwd === '/' ? '' : this.ttyCwd}/${arg.replace(/\/+$/, '')}`;
      }
      return Promise.resolve({ stdout: '', stderr: '', exitCode: 0, cwd: this.ttyCwd, user: 'dictator-liberated' });
    }
    if (trimmed === 'ls' || trimmed === 'ls -la' || trimmed === 'ls -l') {
      const long = trimmed.includes('-l');
      const stdout = long
        ? 'total 24\ndrwxr-xr-x 4 dictator-liberated dictator-liberated 4096 Dec  6 07:30 .\ndrwxr-xr-x 3 root    root    4096 Dec  5 10:00 ..\ndrwxr-xr-x 3 dictator-liberated dictator-liberated 4096 Dec  6 07:10 .hermes\ndrwxr-xr-x 2 dictator-liberated dictator-liberated 4096 Dec  6 07:15 workspace\n-rw-r--r-- 1 dictator-liberated dictator-liberated  512 Dec  6 07:20 README.md\n'
        : 'workspace  README.md  .hermes\n';
      return Promise.resolve({ stdout, stderr: '', exitCode: 0, cwd: this.ttyCwd, user: 'dictator-liberated' });
    }
    if (trimmed === 'uname -a') {
      return Promise.resolve({
        stdout: 'Linux dictator-liberated-guest 6.12.0-amd64 #1 SMP PREEMPT_DYNAMIC x86_64 GNU/Linux\n',
        stderr: '',
        exitCode: 0,
        cwd: this.ttyCwd,
        user: 'dictator-liberated',
      });
    }
    if (trimmed === 'env') {
      const merged = new Map<string, string>([
        ['USER', 'dictator-liberated'],
        ['HOME', '/home/dictator-liberated'],
        ['PWD', this.ttyCwd],
        ['SHELL', '/bin/bash'],
        ['HERMES_GATEWAY', 'http://127.0.0.1:8642'],
      ]);
      for (const [k, v] of this.ttyEnv.entries()) {
        merged.set(k, v);
      }
      const stdout = Array.from(merged.entries())
        .map(([k, v]) => `${k}=${v}`)
        .join('\n')
        .concat('\n');
      return Promise.resolve({
        stdout,
        stderr: '',
        exitCode: 0,
        cwd: this.ttyCwd,
        user: 'dictator-liberated',
      });
    }
    if (trimmed === 'echo' || trimmed.startsWith('echo ')) {
      const rawEcho = trimmed === 'echo' ? '' : trimmed.slice(5);
      let outText: string;
      if (/^'[^']*'$/.test(rawEcho)) {
        outText = rawEcho.slice(1, -1);
      } else if (/^"[^"]*"$/.test(rawEcho)) {
        outText = this.expandTtyVars(rawEcho.slice(1, -1));
      } else {
        outText = this.expandTtyVars(rawEcho);
      }
      return Promise.resolve({
        stdout: `${outText}\n`,
        stderr: '',
        exitCode: 0,
        cwd: this.ttyCwd,
        user: 'dictator-liberated',
      });
    }
    if (trimmed === 'cat /etc/os-release') {
      return Promise.resolve({
        stdout: 'PRETTY_NAME="Debian GNU/Linux 13 (trixie)"\nNAME="Debian GNU/Linux"\nID=debian\n',
        stderr: '',
        exitCode: 0,
        cwd: this.ttyCwd,
        user: 'dictator-liberated',
      });
    }
    if (trimmed === 'hermes --version') {
      return Promise.resolve({
        stdout: 'hermes-agent 1.9.4 (dictator-liberated-guest)\n',
        stderr: '',
        exitCode: 0,
        cwd: this.ttyCwd,
        user: 'dictator-liberated',
      });
    }
    if (trimmed === 'help') {
      return Promise.resolve({
        stdout: 'Available demo commands: whoami, id, pwd, cd <dir>, ls, ls -la, uname -a, env, export KEY=VAL, echo <text>, cat /etc/os-release, hermes --version\n',
        stderr: '',
        exitCode: 0,
        cwd: this.ttyCwd,
        user: 'dictator-liberated',
      });
    }
    const bin = trimmed.split(/\s+/)[0] ?? trimmed;
    return Promise.resolve({
      stdout: '',
      stderr: `bash: ${bin}: command not found\n`,
      exitCode: 127,
      cwd: this.ttyCwd,
      user: 'dictator-liberated',
    });
  }

  public async vmTtyReset(): Promise<VmTtyExecResult> {
    this.ttyCwd = '/home/dictator-liberated';
    this.ttyEnv.clear();
    return Promise.resolve({
      stdout: '',
      stderr: '',
      exitCode: 0,
      cwd: this.ttyCwd,
      user: 'dictator-liberated',
    });
  }

  public async killVmProcess(pid: number): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        vm: {
          ...prev.vm,
          processes: prev.vm.processes.filter((p) => p.pid !== pid),
        },
      })),
    );
  }

  public async installVmPackages(_source: 'apt' | 'pip', names: string): Promise<AppSnapshot> {
    const list = names
      .split(/[\s,]+/)
      .map((s) => s.trim())
      .filter(Boolean);
    if (list.length === 0) return Promise.resolve(this.snapshot);
    this.toast(`Queued ${list.length} package(s) + coalesced idle restart`, 'success');
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        vm: {
          ...prev.vm,
          extraPackages: Array.from(new Set([...prev.vm.extraPackages, ...list])),
          pendingIdleRestart: true,
        },
      })),
    );
  }

  public async restorePreResetCopy(slotId: string): Promise<AppSnapshot> {
    this.toast(`Restored snapshot ${slotId} atomically`, 'success');
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        vm: { ...prev.vm, phase: 'Ready' },
      })),
    );
  }

  public async deletePreResetCopy(slotId: string): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        vm: {
          ...prev.vm,
          preResetSnapshots: prev.vm.preResetSnapshots.filter((s) => s.slotId !== slotId),
        },
      })),
    );
  }

  public async migrateVmStorage(targetPath: string): Promise<AppSnapshot> {
    const next = this.commit((prev) => ({
      ...prev,
      vm: {
        ...prev.vm,
        storage: {
          ...prev.vm.storage,
          active: false,
          locationKind: 'external',
          path: targetPath || '/mnt/external-ssd/dictator-liberated-vm',
          progressPercent: 100,
          unpluggedMissing: false,
        },
      },
    }));
    this.emit('vm://migration-progress', next.vm.storage);
    this.toast(`VM storage migrated to ${next.vm.storage.path}`, 'success');
    return Promise.resolve(next);
  }

  public async revertLocalStorage(): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        vm: {
          ...prev.vm,
          phase: 'Stopped',
          storage: {
            ...prev.vm.storage,
            locationKind: 'local',
            path: '~/.local/share/dictator-liberated/vm',
            unpluggedMissing: false,
            autoResumeArmed: false,
          },
        },
      })),
    );
  }

  public async setDesktopTakeover(active: boolean): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        vm: { ...prev.vm, desktopTakeoverActive: active },
        activeStates: {
          ...prev.activeStates,
          'screen-computer': active ? 'takeover-active' : 'passive-thumbnail',
        },
      })),
    );
  }

  public async openDetachedDesktop(): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        vm: { ...prev.vm, desktopDetachedOpen: true },
      })),
    );
  }

  public async closeDetachedDesktop(): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        vm: { ...prev.vm, desktopDetachedOpen: false, desktopTakeoverActive: false },
      })),
    );
  }

  public async attachDesktopViewport(): Promise<AppSnapshot> {
    return this.getSnapshot();
  }

  public async setUnsavedApiKeyDraft(draft: string): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({ ...prev, unsavedApiKeyDraft: draft })),
    );
  }

  public async clearUnsavedApiKeyDraft(): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({ ...prev, unsavedApiKeyDraft: '' })),
    );
  }

  public async connectApiKeyProvider(
    kind: ProviderAccount['kind'],
    apiKey: string,
  ): Promise<AppSnapshot> {
    const trimmed = apiKey.trim();
    if (trimmed.length < 8 || trimmed.length > 512 || /\s/.test(trimmed)) {
      this.toast('API key must be 8-512 non-whitespace characters', 'error');
      return Promise.resolve(this.snapshot);
    }
    const masked = `${trimmed.slice(0, 6)}••••${trimmed.slice(-4)}`;
    this.toast(`Connected ${kind} & stored key in OS Secret Vault`, 'success');
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        unsavedApiKeyDraft: '',
        models: {
          ...prev.models,
          activeProviderId: kind,
          accounts: prev.models.accounts.map((acc) =>
            acc.kind === kind
              ? { ...acc, connected: true, active: true, maskedCredential: masked, lastError: undefined }
              : { ...acc, active: false },
          ),
        },
        activeStates: { ...prev.activeStates, 'screen-model': 'configured' },
      })),
    );
  }

  public async connectLocalProvider(
    kind: 'local-ollama' | 'local-lmstudio' | 'local-omniroute',
    url: string,
  ): Promise<AppSnapshot> {
    this.toast(`Connected local model server at ${url}`, 'success');
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        models: {
          ...prev.models,
          activeProviderId: kind,
          accounts: prev.models.accounts.map((acc) =>
            acc.kind === kind
              ? { ...acc, connected: true, active: true, baseUrl: url, healthStatus: 'healthy' }
              : { ...acc, active: false },
          ),
        },
        activeStates: { ...prev.activeStates, 'screen-model': 'configured' },
      })),
    );
  }

  public async connectCustomEndpoint(params: {
    id?: string;
    displayName: string;
    baseUrl: string;
    protocol: 'auto' | 'chat-completions' | 'responses';
    modelId: string;
    apiKey: string;
  }): Promise<AppSnapshot> {
    const url = params.baseUrl.trim();
    const isLocalOrLan =
      url.startsWith('http://127.0.0.1') ||
      url.startsWith('http://localhost') ||
      url.startsWith('http://192.168.') ||
      url.startsWith('http://10.') ||
      url.includes('.local');
    if (!url.startsWith('https://') && !isLocalOrLan) {
      this.toast('HTTPS required for remote endpoints; HTTP only allowed on loopback/LAN', 'error');
      return Promise.resolve(this.snapshot);
    }
    const trimmedName = params.displayName.trim() || 'Custom Endpoint';
    const trimmedModel = params.modelId.trim();
    const trimmedKey = params.apiKey.trim();
    const explicitId = params.id?.trim();
    this.toast(`Saved custom endpoint ${trimmedName}`, 'success');
    return Promise.resolve(
      this.commit((prev) => {
        const defaultCustom = prev.models.accounts.find((a) => a.id === 'custom-endpoint');
        const canReuseDefaultSlot = !explicitId && defaultCustom && !defaultCustom.connected;
        let resolvedId: string;
        if (explicitId) {
          resolvedId = explicitId;
        } else if (canReuseDefaultSlot) {
          resolvedId = 'custom-endpoint';
        } else {
          let idx = 2;
          while (prev.models.accounts.some((a) => a.id === `custom-${idx}`)) {
            idx += 1;
          }
          resolvedId = `custom-${idx}`;
        }

        const rotatedCredential = trimmedKey
          ? `${trimmedKey.slice(0, Math.min(4, trimmedKey.length))}••••${trimmedKey.slice(-4)}`
          : undefined;

        const hasExisting = prev.models.accounts.some((a) => a.id === resolvedId);
        const updatedAccounts = hasExisting
          ? prev.models.accounts.map((acc) =>
              acc.id === resolvedId
                ? {
                    ...acc,
                    displayName: trimmedName,
                    connected: true,
                    active: true,
                    baseUrl: url,
                    protocol: params.protocol,
                    maskedCredential: rotatedCredential ?? acc.maskedCredential,
                    suggestedModels: trimmedModel
                      ? Array.from(new Set([trimmedModel, ...(acc.suggestedModels ?? [])]))
                      : acc.suggestedModels,
                  }
                : { ...acc, active: false },
            )
          : [
              ...prev.models.accounts.map((acc) => ({ ...acc, active: false })),
              {
                id: resolvedId,
                kind: 'custom-endpoint' as const,
                displayName: trimmedName,
                connected: true,
                active: true,
                authMethod: 'custom-endpoint' as const,
                baseUrl: url,
                protocol: params.protocol,
                maskedCredential: rotatedCredential,
                suggestedModels: trimmedModel ? [trimmedModel] : undefined,
              },
            ];

        const nextModels = trimmedModel
          ? [
              ...prev.models.availableModels.filter(
                (m) => !(m.providerId === resolvedId && m.id === trimmedModel),
              ),
              {
                id: trimmedModel,
                displayName: `${trimmedModel} (${trimmedName})`,
                providerId: resolvedId,
                providerLabel: trimmedName,
                tier: 'flagship' as const,
                supportsReasoningEffort: true,
                contextWindow: 128_000,
                supportedEfforts: ['low', 'medium', 'high'] as ReasoningEffort[],
                defaultEffort: 'medium' as ReasoningEffort,
              },
            ]
          : prev.models.availableModels.map((m) =>
              m.providerId === resolvedId ? { ...m, providerLabel: trimmedName } : m,
            );

        return {
          ...prev,
          unsavedApiKeyDraft: '',
          models: {
            ...prev.models,
            activeProviderId: resolvedId,
            primaryModelId: trimmedModel || prev.models.primaryModelId,
            accounts: updatedAccounts,
            availableModels: nextModels,
            modelsFetchError: null,
          },
          activeStates: { ...prev.activeStates, 'screen-model': 'configured' },
        };
      }),
    );
  }

  public async activateProvider(providerId: string): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        models: {
          ...prev.models,
          activeProviderId: providerId,
          accounts: prev.models.accounts.map((acc) => ({
            ...acc,
            active: acc.id === providerId,
          })),
        },
      })),
    );
  }

  public async removeProvider(providerId: string): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => {
        const nextAccounts = prev.models.accounts.map((acc) =>
          acc.id === providerId
            ? { ...acc, connected: false, active: false, maskedCredential: undefined }
            : acc,
        );
        const stillActive = nextAccounts.find((a) => a.active && a.connected);
        const fallback = stillActive ?? nextAccounts.find((a) => a.connected) ?? null;
        return {
          ...prev,
          models: {
            ...prev.models,
            activeProviderId: fallback?.id ?? null,
            accounts: nextAccounts.map((a) => ({
              ...a,
              active: fallback ? a.id === fallback.id : false,
            })),
          },
        };
      }),
    );
  }

  public async startNormahubOAuth(): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        models: { ...prev.models, oauthPending: true, oauthExpiresInSec: 300 },
        activeStates: { ...prev.activeStates, 'screen-model': 'oauth-pending' },
      })),
    );
  }

  public async cancelOAuth(): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        models: { ...prev.models, oauthPending: false, oauthExpiresInSec: null },
        activeStates: {
          ...prev.activeStates,
          'screen-model': prev.models.activeProviderId ? 'configured' : 'unconfigured',
        },
      })),
    );
  }

  public async setModelConfig(patch: Partial<AppSnapshot['models']>): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => {
        const primaryChanged =
          patch.primaryModelId !== undefined && patch.primaryModelId !== prev.models.primaryModelId;
        return {
          ...prev,
          models: {
            ...prev.models,
            ...patch,
            fastLaneModelId: primaryChanged ? null : (patch.fastLaneModelId ?? prev.models.fastLaneModelId),
          },
        };
      }),
    );
  }

  public async runModelProbe(): Promise<AppSnapshot> {
    this.toast('Model probe completed: HTTP 410ms · WebSocket pooled 188ms', 'success');
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        models: {
          ...prev.models,
          latestEval: prev.models.latestEval
            ? { ...prev.models.latestEval, httpTtfbMs: 410, wsPooledTtfbMs: 188 }
            : null,
        },
      })),
    );
  }

  public async runEvalSuite(): Promise<AppSnapshot> {
    this.toast('Eval suite passed 25/25 cases', 'success');
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        models: {
          ...prev.models,
          latestEval: {
            suiteName: 'default',
            passed: 25,
            total: 25,
            medianLatencyMs: 1380,
            timestampIso: new Date().toISOString(),
            failedCases: [],
            passToFailRegressions: 0,
            latencyRegressions: 0,
            httpTtfbMs: 405,
            wsPooledTtfbMs: 184,
          },
        },
      })),
    );
  }

  public async saveBotToken(token: string): Promise<AppSnapshot> {
    if (isSlowBotPreview()) {
      await new Promise((r) => setTimeout(r, 1200));
    }
    const trimmed = token.trim();
    if (!BOT_TOKEN_REGEX.test(trimmed)) {
      this.toast('Please check your @BotFather token and try again', 'error');
      return Promise.resolve(
        this.commit((prev) => ({
          ...prev,
          botFather: { ...prev.botFather, lastError: 'Invalid @BotFather token format' },
        })),
      );
    }
    const prefix = trimmed.split(':')[0] ?? '000000';
    this.toast('BotFather token saved to OS Secret Vault; previous pairing reset', 'success');
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        botFather: {
          ...prev.botFather,
          tokenConfigured: true,
          maskedTokenPreview: `${prefix}:••••••••••••••••••••••••••••••`,
          enabled: true,
          pollingState: 'Polling',
          pairingSeal: 'Unpaired',
          pairingFingerprint: null,
          pairingCode: null,
          pairingCodeExpiresInSec: null,
          pairedOwnerHandle: null,
          pairedOwnerChatId: null,
          lastError: null,
        },
        activeStates: { ...prev.activeStates, 'screen-messaging': 'bot-unpaired' },
      })),
    );
  }

  public async removeBotToken(): Promise<AppSnapshot> {
    if (isSlowBotPreview()) {
      await new Promise((r) => setTimeout(r, 1200));
    }
    this.toast('Bot token removed from vault', 'info');
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        botFather: {
          ...prev.botFather,
          enabled: false,
          tokenConfigured: false,
          maskedTokenPreview: null,
          pollingState: 'Off',
          pairingSeal: 'Unpaired',
          pairingFingerprint: null,
          pairingCode: null,
          pairingCodeExpiresInSec: null,
          pairedOwnerHandle: null,
          pairedOwnerChatId: null,
          lastError: null,
        },
        activeStates: { ...prev.activeStates, 'screen-messaging': 'bot-disabled-token' },
      })),
    );
  }

  public async setBotEnabled(enabled: boolean): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        botFather: {
          ...prev.botFather,
          enabled,
          pollingState: enabled && prev.botFather.tokenConfigured ? 'Polling' : 'Off',
        },
      })),
    );
  }

  public async startBotPairing(): Promise<AppSnapshot> {
    if (isSlowBotPreview()) {
      await new Promise((r) => setTimeout(r, 1200));
    }
    const code = buildPairingCode(Date.now());
    this.toast(`Generated 8-char pairing code ${code}`, 'info');
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        botFather: {
          ...prev.botFather,
          enabled: true,
          pollingState: 'Polling',
          pairingCode: code,
          pairingCodeExpiresInSec: 600,
          pairingBurned: false,
          pairingFailuresTotal: 0,
        },
        activeStates: { ...prev.activeStates, 'screen-messaging': 'bot-pairing' },
      })),
    );
  }

  public async completeBotPairingSimulated(ownerHandle = '@dictator_liberated_owner'): Promise<AppSnapshot> {
    this.toast(`Owner ${ownerHandle} paired via HMAC-SHA256 seal`, 'success');
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        botFather: {
          ...prev.botFather,
          pairingSeal: 'Paired',
          pairingFingerprint: '9F2A:4C81:E01B:77D4',
          pairingCode: null,
          pairingCodeExpiresInSec: null,
          pairedOwnerHandle: ownerHandle,
          pairedOwnerChatId: 90421881,
          lastError: null,
        },
      })),
    );
  }

  public async cancelBotPairing(): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        botFather: {
          ...prev.botFather,
          pairingCode: null,
          pairingCodeExpiresInSec: null,
        },
      })),
    );
  }

  public async disconnectBot(): Promise<AppSnapshot> {
    this.toast('Owner DM unpaired', 'info');
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        botFather: {
          ...prev.botFather,
          pairingSeal: 'Unpaired',
          pairingFingerprint: null,
          pairedOwnerHandle: null,
          pairedOwnerChatId: null,
        },
        activeStates: { ...prev.activeStates, 'screen-messaging': 'bot-unpaired' },
      })),
    );
  }

  public async updateTelegramPermissions(
    patch: Partial<AppSnapshot['telegramPolicy']>,
  ): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        telegramPolicy: {
          ...prev.telegramPolicy,
          ...patch,
          maxMessagesPerRead: Math.max(
            5,
            Math.min(100, patch.maxMessagesPerRead ?? prev.telegramPolicy.maxMessagesPerRead),
          ),
        },
      })),
    );
  }

  public async listMtprotoContacts(): Promise<readonly import('./types').TelegramContactItem[]> {
    return Promise.resolve([
      {
        userId: 1000420001,
        displayName: 'Alex Rivera',
        username: '@alex_demo',
        phoneMasked: '+1***2001',
        avatarDataUrl:
          'data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCA2NCA2NCI+PGRlZnM+PGxpbmVhckdyYWRpZW50IGlkPSJnIiB4MT0iMCIgeTE9IjAiIHgyPSIxIiB5Mj0iMSI+PHN0b3Agb2Zmc2V0PSIwJSIgc3RvcC1jb2xvcj0iIzM4YmRmOCIvPjxzdG9wIG9mZnNldD0iMTAwJSIgc3RvcC1jb2xvcj0iIzYzNjZmMSIvPjwvbGluZWFyR3JhZGllbnQ+PC9kZWZzPjxyZWN0IHdpZHRoPSI2NCIgaGVpZ2h0PSI2NCIgcng9IjMyIiBmaWxsPSJ1cmwoI2cpIi8+PGNpcmNsZSBjeD0iMzIiIGN5PSIyNCIgcj0iMTEiIGZpbGw9IiNmZmYiIGZpbGwtb3BhY2l0eT0iMC45MiIvPjxwYXRoIGQ9Ik0xNCA1NGMwLTEwIDgtMTcgMTgtMTdzMTggNyAxOCAxNyIgZmlsbD0iI2ZmZiIgZmlsbC1vcGFjaXR5PSIwLjkyIi8+PC9zdmc+',
      },
      {
        userId: 1000420002,
        displayName: 'Sam Chen',
        username: '@sam_dev',
        phoneMasked: '+1***2002',
      },
      {
        userId: 1000420003,
        displayName: 'Maya Lin',
        username: '@maya_design',
        phoneMasked: '+1***2003',
      },
      {
        userId: 1000420004,
        displayName: 'Liam Brooks',
        username: '@liam_ops',
        phoneMasked: '+1***2004',
      },
    ]);
  }

  public async hydrateMtprotoContactAvatars(
    userIds: readonly number[],
  ): Promise<Record<number, string>> {
    const mockAvatars: Record<number, string> = {
      1000420002:
        'data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCA2NCA2NCI+PHJlY3Qgd2lkdGg9IjY0IiBoZWlnaHQ9IjY0IiByeD0iMzIiIGZpbGw9IiMxMGI5ODEiLz48Y2lyY2xlIGN4PSIzMiIgY3k9IjI0IiByPSIxMSIgZmlsbD0iI2ZmZiIgZmlsbC1vcGFjaXR5PSIwLjkyIi8+PHBhdGggZD0iTTE0IDU0YzAtMTAgOC0xNyAxOC0xN3MxOCA3IDE4IDE3IiBmaWxsPSIjZmZmIiBmaWxsLW9wYWNpdHk9IjAuOTIiLz48L3N2Zz4=',
      1000420003:
        'data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCA2NCA2NCI+PHJlY3Qgd2lkdGg9IjY0IiBoZWlnaHQ9IjY0IiByeD0iMzIiIGZpbGw9IiNmNDNmNWUiLz48Y2lyY2xlIGN4PSIzMiIgY3k9IjI0IiByPSIxMSIgZmlsbD0iI2ZmZiIgZmlsbC1vcGFjaXR5PSIwLjkyIi8+PHBhdGggZD0iTTE0IDU0YzAtMTAgOC0xNyAxOC0xN3MxOCA3IDE4IDE3IiBmaWxsPSIjZmZmIiBmaWxsLW9wYWNpdHk9IjAuOTIiLz48L3N2Zz4=',
      1000420004:
        'data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCA2NCA2NCI+PHJlY3Qgd2lkdGg9IjY0IiBoZWlnaHQ9IjY0IiByeD0iMzIiIGZpbGw9IiNmNTllMGIiLz48Y2lyY2xlIGN4PSIzMiIgY3k9IjI0IiByPSIxMSIgZmlsbD0iI2ZmZiIgZmlsbC1vcGFjaXR5PSIwLjkyIi8+PHBhdGggZD0iTTE0IDU0YzAtMTAgOC0xNyAxOC0xN3MxOCA3IDE4IDE3IiBmaWxsPSIjZmZmIiBmaWxsLW9wYWNpdHk9IjAuOTIiLz48L3N2Zz4=',
    };
    const out: Record<number, string> = {};
    for (const id of userIds) {
      const av = mockAvatars[id];
      if (av) out[id] = av;
    }
    return Promise.resolve(out);
  }

  public async blockTelegramChat(chatIdOrHandle: string): Promise<AppSnapshot> {
    const clean = chatIdOrHandle.trim();
    if (!clean) return Promise.resolve(this.snapshot);
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        telegramPolicy: {
          ...prev.telegramPolicy,
          blockedChatIds: Array.from(new Set([...prev.telegramPolicy.blockedChatIds, clean])),
        },
      })),
    );
  }

  public async unblockTelegramChat(chatIdOrHandle: string): Promise<AppSnapshot> {
    const clean = chatIdOrHandle.trim();
    if (!clean) return Promise.resolve(this.snapshot);
    if (clean === '777000') {
      this.toast('Telegram official service notifications (777000) cannot be unblocked', 'warning');
      return Promise.resolve(this.snapshot);
    }
    const targetLower = clean.toLowerCase();
    const next = this.commit((prev) => ({
      ...prev,
      telegramPolicy: {
        ...prev.telegramPolicy,
        blockedChatIds: prev.telegramPolicy.blockedChatIds.filter(
          (entry) => entry.trim().toLowerCase() !== targetLower,
        ),
      },
    }));
    this.toast(`Unblocked chat ${clean}`, 'info');
    return Promise.resolve(next);
  }

  public async forgetAlwaysAllowRule(ruleId: string): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        telegramPolicy: {
          ...prev.telegramPolicy,
          alwaysAllowedRules: prev.telegramPolicy.alwaysAllowedRules.filter((r) => r.id !== ruleId),
        },
      })),
    );
  }

  public async restoreTamperedPolicy(action: 'restore-baseline' | 'keep-reset'): Promise<AppSnapshot> {
    this.toast(
      action === 'restore-baseline'
        ? 'Restored sealed baseline policy from OS Secret Vault'
        : 'Kept strict policy reset',
      'success',
    );
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        telegramPolicy: {
          ...prev.telegramPolicy,
          tamperDiff: null,
        },
      })),
    );
  }

  public async clearTelegramActivityLog(): Promise<AppSnapshot> {
    this.toast('Cleared Telegram activity log atomically', 'info');
    return Promise.resolve(
      this.commit((prev) => ({ ...prev, telegramActivity: [] })),
    );
  }

  public async getMtprotoAccountStatus(): Promise<AppSnapshot> {
    return Promise.resolve(this.snapshot);
  }

  public async startMtprotoQrLogin(): Promise<AppSnapshot> {
    const token = `dictator-liberated-${Date.now().toString(36)}-${Math.floor(Math.random() * 1e6).toString(36)}`;
    const qrLoginUrl = `tg://login?token=${token}`;
    const next = this.commit((prev) => ({
      ...prev,
      mtproto: {
        ...prev.mtproto,
        authStep: 'qr-ready',
        qrLoginUrl,
        qrExpiresInSec: 30,
        floodWaitSecondsRemaining: null,
        lastError: null,
      },
    }));
    this.emit('telegram://mtproto-qr-updated', { qrLoginUrl });
    this.emit('telegram://mtproto-auth-state', next.mtproto);
    return Promise.resolve(next);
  }

  public async pollMtprotoQrLogin(simulateComplete = false): Promise<AppSnapshot> {
    if (simulateComplete) {
      const next = this.commit((prev) => ({
        ...prev,
        mtproto: {
          ...prev.mtproto,
          authStep: 'connected',
          accountLabel: '+1 •••• 4821 · @dictator_liberated_personal',
          ...{ displayName: 'Personal Owner', avatarDataUrl: null as string | null },
          qrLoginUrl: null,
          qrExpiresInSec: null,
          maskedPhoneHint: '+1 •••• 4821',
          floodWaitSecondsRemaining: null,
          lastError: null,
          sessionVaultStorage: 'host-secret-vault',
        },
      }));
      this.emit('telegram://mtproto-auth-state', next.mtproto);
      this.toast('Personal Telegram account connected & vaulted on host', 'success');
      return Promise.resolve(next);
    }

    const token = `dictator-liberated-${Date.now().toString(36)}-r`;
    const qrLoginUrl = `tg://login?token=${token}`;
    const next = this.commit((prev) => ({
      ...prev,
      mtproto: {
        ...prev.mtproto,
        authStep: 'qr-ready',
        qrLoginUrl,
        qrExpiresInSec: 30,
        lastError: null,
      },
    }));
    this.emit('telegram://mtproto-qr-updated', { qrLoginUrl });
    this.emit('telegram://mtproto-auth-state', next.mtproto);
    return Promise.resolve(next);
  }

  public async startMtprotoPhoneLogin(phoneNumber: string): Promise<AppSnapshot> {
    const clean = phoneNumber.trim();
    const digits = clean.replace(/\D/g, '');
    if (!clean) {
      const next = this.commit((prev) => ({
        ...prev,
        mtproto: {
          ...prev.mtproto,
          authStep: 'awaiting-phone',
          lastError: null,
        },
      }));
      this.emit('telegram://mtproto-auth-state', next.mtproto);
      return Promise.resolve(next);
    }
    if (digits.length < 7 || digits.length > 15) {
      const next = this.commit((prev) => ({
        ...prev,
        mtproto: {
          ...prev.mtproto,
          authStep: 'awaiting-phone',
          lastError: 'Enter a valid international phone number (e.g. +1 555 010 4821)',
        },
      }));
      this.emit('telegram://mtproto-auth-state', next.mtproto);
      return Promise.resolve(next);
    }
    const maskedPhoneHint = `+${digits.slice(0, Math.min(2, digits.length))} •••• ${digits.slice(-4)}`;
    const next = this.commit((prev) => ({
      ...prev,
      mtproto: {
        ...prev.mtproto,
        authStep: 'awaiting-code',
        maskedPhoneHint,
        qrLoginUrl: null,
        qrExpiresInSec: null,
        floodWaitSecondsRemaining: null,
        lastError: null,
      },
    }));
    this.emit('telegram://mtproto-auth-state', next.mtproto);
    return Promise.resolve(next);
  }

  public async submitMtprotoCode(code: string): Promise<AppSnapshot> {
    const clean = code.trim();
    if (!/^\d{5,6}$/.test(clean)) {
      const next = this.commit((prev) => ({
        ...prev,
        mtproto: {
          ...prev.mtproto,
          authStep: 'awaiting-code',
          lastError: 'Enter the 5- or 6-digit login code sent to your Telegram app',
        },
      }));
      this.emit('telegram://mtproto-auth-state', next.mtproto);
      return Promise.resolve(next);
    }
    const next = this.commit((prev) => ({
      ...prev,
      mtproto: {
        ...prev.mtproto,
        authStep: 'awaiting-2fa',
        twoFactorHint: 'Host passphrase',
        lastError: null,
      },
    }));
    this.emit('telegram://mtproto-auth-state', next.mtproto);
    return Promise.resolve(next);
  }

  public async mtprotoResendCode(): Promise<AppSnapshot> {
    const next = this.commit((prev) => ({
      ...prev,
      mtproto: {
        ...prev.mtproto,
        authStep: 'awaiting-code',
        lastError: null,
      },
    }));
    this.emit('telegram://mtproto-auth-state', next.mtproto);
    this.toast('Verification code resent to Telegram', 'info');
    return Promise.resolve(next);
  }

  public async submitMtproto2fa(password: string): Promise<AppSnapshot> {
    if (!password.trim()) {
      const next = this.commit((prev) => ({
        ...prev,
        mtproto: {
          ...prev.mtproto,
          authStep: 'awaiting-2fa',
          lastError: 'Two-step verification password is required',
        },
      }));
      this.emit('telegram://mtproto-auth-state', next.mtproto);
      return Promise.resolve(next);
    }
    const next = this.commit((prev) => ({
      ...prev,
      mtproto: {
        ...prev.mtproto,
        authStep: 'connected',
        accountLabel: `${prev.mtproto.maskedPhoneHint ?? '+1 •••• 4821'} · @dictator_liberated_personal`,
        ...{ displayName: 'Personal Owner', avatarDataUrl: null as string | null },
        qrLoginUrl: null,
        qrExpiresInSec: null,
        twoFactorHint: null,
        floodWaitSecondsRemaining: null,
        lastError: null,
        sessionVaultStorage: 'host-secret-vault',
      },
    }));
    this.emit('telegram://mtproto-auth-state', next.mtproto);
    this.toast('Personal Telegram account connected & vaulted on host', 'success');
    return Promise.resolve(next);
  }

  public async logoutMtproto(): Promise<AppSnapshot> {
    const next = this.commit((prev) => ({
      ...prev,
      mtproto: {
        ...prev.mtproto,
        authStep: 'disconnected',
        accountLabel: null,
        ...{ displayName: null as string | null, avatarDataUrl: null as string | null },
        qrLoginUrl: null,
        qrExpiresInSec: null,
        maskedPhoneHint: null,
        twoFactorHint: null,
        floodWaitSecondsRemaining: null,
        lastError: null,
        sessionVaultStorage: 'none',
        hybridModeActive: false,
        fastPathUnlocked: false,
        personalWatchUnlocked: false,
      },
    }));
    this.emit('telegram://mtproto-auth-state', next.mtproto);
    this.toast('Personal Telegram session wiped from OS Secret Vault', 'info');
    return Promise.resolve(next);
  }

  public async logoutMtprotoAccount(): Promise<AppSnapshot> {
    return this.logoutMtproto();
  }

  public async setMtprotoAiToolsEnabled(enabled: boolean): Promise<AppSnapshot> {
    const next = this.commit((prev) => ({
      ...prev,
      mtproto: {
        ...prev.mtproto,
        aiToolsEnabled: enabled,
      },
    }));
    this.emit('telegram://mtproto-auth-state', next.mtproto);
    this.toast(
      enabled
        ? 'Personal Telegram AI tools enabled'
        : 'Personal Telegram AI tools paused (session preserved)',
      enabled ? 'success' : 'info',
    );
    return Promise.resolve(next);
  }

  public getSimulatedMcpToolNames(): readonly string[] {
    const baseTools = ['web_search', 'web_fetch', 'memory_save', 'memory_search'];
    const mtprotoTools =
      this.snapshot.mtproto.authStep === 'connected' &&
      (this.snapshot.mtproto.aiToolsEnabled ?? true)
        ? ['telegram_search_chats', 'telegram_list_dialogs', 'telegram_read_messages', 'telegram_send_message']
        : [];
    return [...baseTools, ...mtprotoTools];
  }

  public async setMtprotoApiOverride(
    override: { readonly apiId: string; readonly apiHash: string } | null,
  ): Promise<AppSnapshot> {
    if (!override) {
      const next = this.commit((prev) => ({
        ...prev,
        mtproto: {
          ...prev.mtproto,
          apiCredentialsConfigured: true,
          apiCredentialsSource: 'build-env',
          customApiIdOverride: null,
          hasCustomApiHashOverride: false,
          lastError: null,
        },
      }));
      this.emit('telegram://mtproto-auth-state', next.mtproto);
      this.toast('Cleared custom API override; using build environment credentials', 'info');
      return Promise.resolve(next);
    }
    const cleanId = override.apiId.trim();
    const cleanHash = override.apiHash.trim();
    if (!/^\d{4,12}$/.test(cleanId) || cleanHash.length < 16) {
      this.toast('API ID must be numeric (4-12 digits) and API Hash at least 16 chars', 'error');
      return Promise.resolve(
        this.commit((prev) => ({
          ...prev,
          mtproto: {
            ...prev.mtproto,
            lastError: 'Invalid API ID or API Hash format',
          },
        })),
      );
    }
    const next = this.commit((prev) => ({
      ...prev,
      mtproto: {
        ...prev.mtproto,
        apiCredentialsConfigured: true,
        apiCredentialsSource: 'custom-override',
        customApiIdOverride: cleanId,
        hasCustomApiHashOverride: true,
        lastError: null,
      },
    }));
    this.emit('telegram://mtproto-auth-state', next.mtproto);
    this.toast('API override saved to host OS Secret Vault', 'success');
    return Promise.resolve(next);
  }

  public async resolveConfirmation(
    channel: 'desktop' | 'bot',
    outcome: 'approved' | 'declined',
    remember?: boolean,
    _tokenHex?: string,
  ): Promise<AppSnapshot> {
    this.pendingRuntimeConfirm = null;
    // Atomic SingleWinnerLock: first responder wins
    if (this.snapshot.activeConfirmation.winnerOutcome !== 'pending') {
      return Promise.resolve(this.snapshot);
    }

    const next = this.commit((prev) => {
      const remembered =
        remember && outcome === 'approved'
          ? [
              {
                id: `rem-${Date.now()}`,
                decision: 'always-allow' as const,
                actionTitle: prev.activeConfirmation.toolLabel,
                scopeLabel: prev.activeConfirmation.callerOrigin,
                savedIso: new Date().toISOString(),
              },
              ...prev.hostDesktop.rememberedAnswers,
            ]
          : prev.hostDesktop.rememberedAnswers;

      return {
        ...prev,
        hostDesktop: { ...prev.hostDesktop, rememberedAnswers: remembered },
        activeConfirmation: {
          ...prev.activeConfirmation,
          botWinnerState: channel === 'desktop' ? 'desktop-won' : 'bot-won',
          winnerOutcome: outcome,
        },
      };
    });

    this.emit('confirm://prompt-resolved', {
      id: next.activeConfirmation.id,
      winner: channel,
      outcome,
    });
    this.toast(
      `${channel === 'desktop' ? 'Desktop' : 'BotFather'} claimed lock: ${outcome}`,
      outcome === 'approved' ? 'success' : 'warning',
    );
    return Promise.resolve(next);
  }

  public async getActiveConfirmationPrompt(): Promise<RuntimeConfirmRequest | null> {
    return Promise.resolve(this.pendingRuntimeConfirm);
  }

  public async getActiveReplyToast(): Promise<ReplyToastPayload | null> {
    return Promise.resolve(this.replyToastPreview);
  }

  public async dismissReplyToast(): Promise<void> {
    this.replyToastPreview = null;
    return Promise.resolve();
  }

  public async openChatFromReplyToast(conversationId: string): Promise<void> {
    this.replyToastPreview = null;
    await this.navigate('screen-chat');
    this.toast(`Opened chat ${conversationId}`, 'info');
  }

  public async resetConfirmationRace(): Promise<AppSnapshot> {
    const next = this.commit((prev) => ({
      ...prev,
      activeConfirmation: {
        ...prev.activeConfirmation,
        id: `confirm-${Date.now()}`,
        botWinnerState: 'active',
        winnerOutcome: 'pending',
      },
    }));
    this.pendingRuntimeConfirm = next.activeConfirmation;
    return Promise.resolve(next);
  }

  public async updateHostScriptRule(
    scriptId: AppSnapshot['hostDesktop']['scripts'][number]['id'],
    decision: AppSnapshot['telegramPolicy']['readSearchRule'],
  ): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        hostDesktop: {
          ...prev.hostDesktop,
          scripts: prev.hostDesktop.scripts.map((s) =>
            s.id === scriptId ? { ...s, decision } : s,
          ),
        },
      })),
    );
  }

  public async setHostDesktopPrefs(patch: {
    scriptsMasterEnabled?: boolean;
  }): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        hostDesktop: {
          ...prev.hostDesktop,
          ...patch,
          vaultSaveError: null,
        },
      })),
    );
  }

  public async forgetRememberedAnswer(id: string): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        hostDesktop: {
          ...prev.hostDesktop,
          rememberedAnswers: prev.hostDesktop.rememberedAnswers.filter((r) => r.id !== id),
        },
      })),
    );
  }

  public async saveSecret(name: string, value: string, exportToVm: boolean): Promise<AppSnapshot> {
    const upper = name.trim().toUpperCase();
    if (!SECRET_NAME_REGEX.test(upper)) {
      this.toast('Secret name must be 1-64 characters of A-Z, 0-9, _', 'error');
      return Promise.resolve(this.snapshot);
    }
    if (!value) {
      this.toast('Secret value cannot be empty', 'error');
      return Promise.resolve(this.snapshot);
    }
    this.toast(`Saved secret ${upper} to OS Secret Vault`, 'success');
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        secrets: {
          ...prev.secrets,
          storedSecrets: [
            {
              name: upper,
              maskedPreview: '••••••••••••••',
              exportToVm,
              updatedIso: new Date().toISOString(),
            },
            ...prev.secrets.storedSecrets.filter((s) => s.name !== upper),
          ],
        },
        activeStates: { ...prev.activeStates, 'screen-secrets': 'stored-masked' },
      })),
    );
  }

  public async deleteSecret(name: string): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => {
        const nextList = prev.secrets.storedSecrets.filter((s) => s.name !== name);
        return {
          ...prev,
          secrets: { ...prev.secrets, storedSecrets: nextList },
          activeStates: {
            ...prev.activeStates,
            'screen-secrets': nextList.length === 0 ? 'empty' : 'stored-masked',
          },
        };
      }),
    );
  }

  public async respondSecretRequest(
    requestId: string,
    value: string | null,
    opts?: { name?: string; exportToVm?: boolean },
  ): Promise<AppSnapshot> {
    const req = this.snapshot.secrets.pendingRequests.find((r) => r.id === requestId);
    if (!req) return Promise.resolve(this.snapshot);
    const effectiveName = (opts?.name?.trim() || req.secretName).toUpperCase();
    const effectiveExport = opts?.exportToVm ?? true;
    return Promise.resolve(
      this.commit((prev) => {
        const remaining = prev.secrets.pendingRequests.filter((r) => r.id !== requestId);
        const storedSecrets =
          value && value.trim().length > 0
            ? [
                {
                  name: effectiveName,
                  maskedPreview: '••••••••••••••',
                  exportToVm: effectiveExport,
                  updatedIso: new Date().toISOString(),
                },
                ...prev.secrets.storedSecrets.filter((s) => s.name !== effectiveName),
              ]
            : prev.secrets.storedSecrets;
        return {
          ...prev,
          secrets: { ...prev.secrets, pendingRequests: remaining, storedSecrets },
        };
      }),
    );
  }

  public async approvePendingSecret(
    requestId: string,
    value: string,
    opts?: { name?: string; exportToVm?: boolean },
  ): Promise<AppSnapshot> {
    return this.respondSecretRequest(requestId, value, opts);
  }

  public async declinePendingSecret(requestId: string): Promise<AppSnapshot> {
    return this.respondSecretRequest(requestId, null);
  }

  public async installPlugin(addonId: string): Promise<AppSnapshot> {
    const normalizedId = addonId === 'desktop-xfce' ? 'desktop' : addonId;
    const addon = this.snapshot.plugins.vmAddons.find((a) => a.id === normalizedId);
    const progress: VmAddonInstallProgress = {
      addonId: normalizedId,
      addonName: addon?.name ?? normalizedId,
      sizeLabel: addon?.sizeLabel ?? '~250 MB',
      stageIndex: 8,
      stageTotal: 14,
      stageName: ADDON_14_STAGES[7],
      progressPercent: 58,
      elapsedSeconds: 72,
      logLines: [
        `[stage 6/14] installing ${addon?.name ?? addonId} base layer`,
        `[stage 7/14] writing 0600 runtime env`,
        `[stage 8/14] pip wheel verification complete`,
      ],
    };
    const next = this.commit((prev) => ({
      ...prev,
      plugins: { ...prev.plugins, activeInstall: progress },
      activeStates: { ...prev.activeStates, 'screen-plugins': 'install-progress' },
    }));
    this.emit('plugin://install-progress', progress);
    return Promise.resolve(next);
  }

  public async cancelPluginInstall(): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        plugins: { ...prev.plugins, activeInstall: null },
      })),
    );
  }

  public async retryFailedPlugin(addonId: string): Promise<AppSnapshot> {
    return this.installPlugin(addonId);
  }

  public async connectVmService(serviceId: string): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        plugins: {
          ...prev.plugins,
          vmServices: prev.plugins.vmServices.map((s) =>
            s.id === serviceId ? { ...s, installed: true, connected: !s.connected } : s,
          ),
        },
      })),
    );
  }

  public async disconnectVmService(serviceId: string): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        plugins: {
          ...prev.plugins,
          vmServices: prev.plugins.vmServices.map((s) =>
            s.id === serviceId ? { ...s, connected: false } : s,
          ),
        },
      })),
    );
  }

  public async importMcpServer(spec: string | McpServerFormInput): Promise<AppSnapshot> {
    if (typeof spec === 'string') {
      const trimmed = spec.trim();
      if (!trimmed) return Promise.resolve(this.snapshot);
      if (this.snapshot.plugins.hostMcpServers.length >= 20) {
        this.toast('Maximum 20 Host MCP servers reached', 'warning');
        return Promise.resolve(this.snapshot);
      }
      const isHttp = trimmed.startsWith('http://') || trimmed.startsWith('https://');
      this.toast(`Imported Host MCP server (${trimmed.slice(0, 32)})`, 'success');
      return Promise.resolve(
        this.commit((prev) => ({
          ...prev,
          plugins: {
            ...prev.plugins,
            hostMcpServers: [
              ...prev.plugins.hostMcpServers,
              {
                id: `custom-mcp-${Date.now()}`,
                name: trimmed.slice(0, 48),
                preset: false,
                optionalAdapter: false,
                availableOnPlatform: true,
                connected: true,
                transport: isHttp ? 'streamable-http' : 'stdio',
                advertisedToolsCount: 4,
                lastError: null,
                url: isHttp ? trimmed : undefined,
                command: trimmed,
                hasAuthToken: false,
                envKeys: [],
                headerKeys: [],
                rules: [
                  { id: 'exec', label: 'Invoke custom MCP tool', kind: 'interact', decision: 'confirm' },
                ],
              },
            ],
          },
        })),
      );
    }

    const id =
      spec.id
        .trim()
        .toLowerCase()
        .replace(/[^a-z0-9-_]/g, '-')
        .slice(0, 48) || `custom-mcp-${Date.now()}`;
    const rawUrl = spec.url?.trim() || undefined;
    const rawCmd = spec.command?.trim() || rawUrl || '';
    if (!rawCmd) return Promise.resolve(this.snapshot);
    const transport: 'stdio' | 'streamable-http' =
      spec.transport ??
      (rawUrl || rawCmd.startsWith('http://') || rawCmd.startsWith('https://')
        ? 'streamable-http'
        : 'stdio');
    const existing = this.snapshot.plugins.hostMcpServers.find((s) => s.id === id);
    if (!existing && this.snapshot.plugins.hostMcpServers.length >= 20) {
      this.toast('Maximum 20 Host MCP servers reached', 'warning');
      return Promise.resolve(this.snapshot);
    }
    const envKeys = spec.env ? Object.keys(spec.env).filter((k) => k.trim().length > 0) : [];
    const headerKeys = spec.headers
      ? Object.keys(spec.headers).filter(
          (k) => k.trim().length > 0 && k.toLowerCase() !== 'authorization',
        )
      : [];
    const hasAuthToken = Boolean(spec.authToken?.trim()) || Boolean(existing?.hasAuthToken);
    this.toast(`Saved MCP server "${id}"`, 'success');
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        plugins: {
          ...prev.plugins,
          hostMcpServers: [
            ...prev.plugins.hostMcpServers.filter((s) => s.id !== id),
            {
              id,
              name: id,
              preset: false,
              optionalAdapter: false,
              availableOnPlatform: true,
              connected: true,
              transport,
              advertisedToolsCount: 4,
              lastError: null,
              url: transport === 'streamable-http' ? rawUrl ?? rawCmd : undefined,
              command: rawCmd,
              hasAuthToken,
              envKeys: envKeys.length > 0 ? envKeys : (existing?.envKeys ?? []),
              headerKeys,
              rules: existing?.rules ?? [
                { id: 'exec', label: 'Invoke custom MCP tool', kind: 'interact', decision: 'confirm' },
              ],
            },
          ],
        },
      })),
    );
  }

  public async testMcpServer(spec: string | McpServerFormInput): Promise<McpServerTestResult> {
    const rawUrl = typeof spec === 'string' ? spec.trim() : (spec.url?.trim() ?? '');
    const rawCmd = typeof spec === 'string' ? spec.trim() : (spec.command?.trim() ?? rawUrl);
    const transport: 'stdio' | 'streamable-http' =
      typeof spec !== 'string' && spec.transport
        ? spec.transport
        : rawUrl.startsWith('http://') ||
            rawUrl.startsWith('https://') ||
            rawCmd.startsWith('http://') ||
            rawCmd.startsWith('https://')
          ? 'streamable-http'
          : 'stdio';
    if (!rawCmd) {
      return Promise.resolve({
        ok: false,
        transport,
        statusMessage: transport === 'streamable-http' ? 'URL cannot be empty' : 'Command cannot be empty',
        toolsCount: 0,
        toolNames: [],
      });
    }
    return Promise.resolve({
      ok: true,
      transport,
      statusMessage: 'Connected · 4 tools discovered',
      toolsCount: 4,
      toolNames: ['search_issues', 'create_issue', 'list_projects', 'get_user'],
    });
  }

  public async connectHostMcpPreset(serverId: string): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        plugins: {
          ...prev.plugins,
          hostMcpServers: prev.plugins.hostMcpServers.map((s) =>
            s.id === serverId ? { ...s, connected: !s.connected } : s,
          ),
        },
      })),
    );
  }

  public async disconnectHostMcpPreset(serverId: string): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        plugins: {
          ...prev.plugins,
          hostMcpServers: prev.plugins.hostMcpServers.map((s) =>
            s.id === serverId ? { ...s, connected: false } : s,
          ),
        },
      })),
    );
  }

  public async updateMcpToolRule(
    serverId: string,
    ruleId: string,
    decision: AppSnapshot['telegramPolicy']['readSearchRule'],
  ): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        plugins: {
          ...prev.plugins,
          hostMcpServers: prev.plugins.hostMcpServers.map((s) =>
            s.id === serverId
              ? {
                  ...s,
                  rules: s.rules.map((r) => (r.id === ruleId ? { ...r, decision } : r)),
                }
              : s,
          ),
        },
      })),
    );
  }

  public async addMemory(
    kind: AppSnapshot['memory']['savedMemories'][number]['kind'],
    content: string,
  ): Promise<AppSnapshot> {
    const trimmed = content.trim();
    if (!trimmed) return Promise.resolve(this.snapshot);
    if (trimmed.length > 500) {
      this.toast('Memory entry exceeds 500-character limit', 'error');
      return Promise.resolve(this.snapshot);
    }
    // 12-digit secret/account guard
    const digitsOnly = trimmed.replace(/\D/g, '');
    if (digitsOnly.length >= 12) {
      this.toast('Rejected: memory appears to contain >= 12 digits (card/account guard)', 'error');
      return Promise.resolve(this.snapshot);
    }
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        memory: {
          ...prev.memory,
          savedMemories: [
            {
              id: `mem-${Date.now()}`,
              kind,
              content: trimmed,
              source: 'User added',
              ageLabel: 'just now',
              uses: 1,
            },
            ...prev.memory.savedMemories.slice(0, 399),
          ],
        },
      })),
    );
  }

  public async forgetMemory(memoryId: string): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        memory: {
          ...prev.memory,
          savedMemories: prev.memory.savedMemories.filter((m) => m.id !== memoryId),
        },
      })),
    );
  }

  public async queryDeepMemory(query: string): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        memory: {
          ...prev.memory,
          lastRecallQuery: query,
          lastRecallAnswer: query.trim()
            ? `Recalled from ${prev.memory.deepMemoryFactsCount} facts (gen ${prev.memory.clearGeneration}): Avoid scheduling meetings before 10:00 UTC on Tuesdays.`
            : null,
        },
      })),
    );
  }

  public async setMemoryPrefs(patch: {
    deepMemoryEnabled?: boolean;
    learnFromMessagingUsage?: boolean;
    runDailyReview?: boolean;
  }): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => {
        const turningOffLearn = patch.learnFromMessagingUsage === false;
        const nowIso = new Date().toISOString();
        return {
          ...prev,
          memory: {
            ...prev.memory,
            ...(patch.deepMemoryEnabled !== undefined
              ? { deepMemoryEnabled: patch.deepMemoryEnabled }
              : {}),
            ...(patch.learnFromMessagingUsage !== undefined
              ? { learnFromMessagingUsage: patch.learnFromMessagingUsage }
              : {}),
            usageEvents30dCount: turningOffLearn ? 0 : prev.memory.usageEvents30dCount,
            ...(patch.runDailyReview
              ? {
                  lastReflectionIso: nowIso,
                  lastDailyReflectionLabel: 'just now',
                }
              : {}),
          },
        };
      }),
    );
  }

  public async clearAllMemories(): Promise<AppSnapshot> {
    this.toast('Cleared all memories & incremented clear_generation', 'warning');
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        memory: {
          ...prev.memory,
          clearGeneration: prev.memory.clearGeneration + 1,
          savedMemories: [],
          lessonsAndRecipes: [],
          usageEvents30dCount: 0,
          deepMemoryFactsCount: 0,
          deepMemoryObservationsCount: 0,
          lastRecallAnswer: null,
        },
        activeStates: { ...prev.activeStates, 'screen-memory': 'empty-state' },
      })),
    );
  }

  public async updateDictationConfig(
    patch: Partial<AppSnapshot['dictation']>,
  ): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => {
        const normalizeSnap = (
          raw: unknown,
        ): AppSnapshot['dictation']['hudSnapPosition'] | undefined => {
          if (typeof raw !== 'string') return undefined;
          const v = raw.trim().toLowerCase().replace(/_/g, '-');
          if (
            v === 'top-left' ||
            v === 'top-center' ||
            v === 'top-right' ||
            v === 'center-left' ||
            v === 'center' ||
            v === 'center-right' ||
            v === 'bottom-left' ||
            v === 'bottom-center' ||
            v === 'bottom-right'
          ) {
            return v;
          }
          if (v === 'top') return 'top-center';
          if (v === 'bottom' || v === 'caret' || v === 'hidden') return 'bottom-center';
          if (v === 'left') return 'center-left';
          if (v === 'right') return 'center-right';
          return undefined;
        };
        const resolvedSnap =
          normalizeSnap(patch.hudSnapPosition) ??
          (patch.hudSnapPosition === undefined && patch.hudPosition !== undefined
            ? normalizeSnap(patch.hudPosition)
            : undefined);
        const derivedHudPos =
          patch.hudPosition !== undefined
            ? patch.hudPosition
            : resolvedSnap !== undefined
              ? resolvedSnap.startsWith('top')
                ? ('top' as const)
                : ('bottom' as const)
              : undefined;
        return {
          ...prev,
          dictation: {
            ...prev.dictation,
            ...patch,
            ...(resolvedSnap !== undefined ? { hudSnapPosition: resolvedSnap } : {}),
            ...(derivedHudPos !== undefined ? { hudPosition: derivedHudPos } : {}),
          },
          activeStates:
            patch.enabled !== undefined
              ? { ...prev.activeStates, 'screen-dictation': patch.enabled ? 'ready' : 'disabled' }
              : prev.activeStates,
        };
      }),
    );
  }

  public async advanceOnboarding(step: AppSnapshot['dictation']['onboardingStep']): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        dictation: {
          ...prev.dictation,
          onboardingStep: step,
          onboardingComplete: step === 'step5' ? true : prev.dictation.onboardingComplete,
          enabled: step === 'step5' ? true : prev.dictation.enabled,
        },
        activeStates: {
          ...prev.activeStates,
          'screen-onboarding': step,
          ...(step === 'step5' ? { 'screen-dictation': 'ready' as const } : {}),
        },
      })),
    );
  }

  public async listAudioDevices(): Promise<
    readonly {
      readonly uid: string;
      readonly name: string;
      readonly transport: string;
      readonly isDefault: boolean;
    }[]
  > {
    return Promise.resolve([
      {
        uid: 'auto-builtin',
        name: 'Automatic (System Default)',
        transport: 'PipeWire',
        isDefault: true,
      },
      {
        uid: 'alsa_input.pci-0000_00_1f.3.analog-stereo',
        name: 'Built-in Audio Analog Stereo',
        transport: 'Built-in',
        isDefault: true,
      },
      {
        uid: 'alsa_input.usb-condenser.mono',
        name: 'USB Condenser Microphone',
        transport: 'USB',
        isDefault: false,
      },
    ]);
  }

  public async startLiveDictation(
    deviceUid?: string | null,
    insertText?: boolean,
    suppressHud?: boolean,
  ): Promise<AppSnapshot> {
    this.lastLiveInsertText = insertText;
    await this.startMicMonitor(deviceUid);
    const next = this.commit((prev) => ({
      ...prev,
      dictation: {
        ...prev.dictation,
        hudPreviewPhase: 'listening',
        hudPreviewRms: 0.44,
      },
      activeStates: { ...prev.activeStates, 'screen-hud': 'listening' },
    }));
    if (!suppressHud) {
      this.emit('dictation://hud-state', {
        phase: 'listening',
        rmsLevel: 0.44,
        peakLevel: 0.68,
        committedText: '',
        volatileText: '',
        rtl: isRtlLocale(next.locale),
        noticeKind: null,
        animStyle: next.dictation.processingStyle,
      });
    }
    return next;
  }

  public async stopLiveDictation(insertText?: boolean): Promise<{
    readonly ok: boolean;
    readonly transcript: string | null;
    readonly durationMs: number;
    readonly source: string;
    readonly statusMessage: string;
    readonly peakDbfs?: number;
  }> {
    const effectiveInsert = insertText ?? this.lastLiveInsertText;
    this.lastLiveInsertText = undefined;
    await this.stopMicMonitor();
    const next = this.commit((prev) => ({
      ...prev,
      dictation: {
        ...prev.dictation,
        hudPreviewPhase: 'hidden-armed',
      },
      activeStates: { ...prev.activeStates, 'screen-hud': 'hidden-armed' },
    }));
    this.emit('dictation://hud-state', {
      phase: 'hidden-armed',
      rmsLevel: 0,
      peakLevel: 0,
      committedText: '',
      volatileText: '',
      rtl: isRtlLocale(next.locale),
      noticeKind: null,
      animStyle: next.dictation.processingStyle,
    });
    if (next.vm.phase !== 'Ready' || !next.dictation.whisperInstalled) {
      return {
        ok: false,
        transcript: null,
        durationMs: 2400,
        source: 'none',
        statusMessage:
          'Recorded 2.4s from microphone. Start the Virtual Computer and install Whisper to transcribe locally.',
        peakDbfs: -18,
      };
    }
    const transcript = 'Hello, this is a live Dictator dictation test.';
    const shortcutTarget = next.dictation.voiceShortcutTarget ?? 'chat';
    let statusMessage = 'Transcribed 2.4s via Whisper';
    if (effectiveInsert === undefined && shortcutTarget !== 'insert') {
      const sorted = Array.from(this.chatConversations.values()).sort(
        (a, b) => b.summary.updatedAtMs - a.summary.updatedAtMs,
      );
      let targetId =
        sorted.find((c) => c.summary.channel === 'desktop')?.summary.id ?? sorted[0]?.summary.id;
      if (!targetId) {
        const created = await this.hermesCreateConversation('Voice Chat', 'desktop');
        targetId = created.summary.id;
      }
      if (this.chatStreamTimers.has(targetId)) {
        const pos = this.enqueueMockChatTurn(targetId, transcript, [], 'voice');
        const title = this.chatConversations.get(targetId)?.summary.title || 'Chat';
        statusMessage = `Queued in ${title} (#${pos})`;
        this.emit('dictator-liberated://voice-dispatched', {
          conversationId: targetId,
          title,
          queuedPosition: pos,
          preview: transcript,
        });
      } else {
        await this.hermesSendMessage(targetId, transcript).catch(() => undefined);
        this.notifyChatConversationsUpdated(targetId);
        const title = this.chatConversations.get(targetId)?.summary.title || 'Chat';
        this.emit('dictator-liberated://voice-dispatched', {
          conversationId: targetId,
          title,
          queuedPosition: null,
          preview: transcript,
        });
      }
    }
    return {
      ok: true,
      transcript,
      durationMs: 2400,
      source: 'whisper',
      statusMessage,
      peakDbfs: -18,
    };
  }

  public async cancelLiveDictation(): Promise<AppSnapshot> {
    this.lastLiveInsertText = undefined;
    await this.stopMicMonitor();
    const next = this.commit((prev) => ({
      ...prev,
      dictation: {
        ...prev.dictation,
        hudPreviewPhase: 'hidden-armed',
      },
      activeStates: { ...prev.activeStates, 'screen-hud': 'hidden-armed' },
    }));
    this.emit('dictation://hud-state', {
      phase: 'hidden-armed',
      rmsLevel: 0,
      peakLevel: 0,
      committedText: '',
      volatileText: '',
      rtl: isRtlLocale(next.locale),
      noticeKind: null,
      animStyle: next.dictation.processingStyle,
    });
    void this.playSoundCue('cancel');
    return next;
  }

  public async playSoundCue(cue: SoundCueId): Promise<void> {
    const { soundEffectsEnabled, soundVolume } = this.snapshot.dictation;
    if (!soundEffectsEnabled || soundVolume <= 0) {
      return;
    }
    if (typeof window === 'undefined') {
      return;
    }
    const AudioCtxCtor =
      window.AudioContext ??
      (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
    if (typeof AudioCtxCtor !== 'function') {
      return;
    }
    try {
      const ctx = this.previewAudioCtx ?? new AudioCtxCtor();
      this.previewAudioCtx = ctx;
      if (ctx.state === 'suspended') {
        await ctx.resume().catch(() => undefined);
      }
      const gainScale = Math.min(1, Math.max(0.05, soundVolume / 100)) * 0.24;
      const now = ctx.currentTime;

      const scheduleNote = (freq: number, startOffset: number, decaySec: number, gainMul = 1) => {
        const osc = ctx.createOscillator();
        const overtone = ctx.createOscillator();
        const gain = ctx.createGain();
        const overtoneGain = ctx.createGain();

        osc.type = 'sine';
        osc.frequency.setValueAtTime(freq, now + startOffset);
        overtone.type = 'triangle';
        overtone.frequency.setValueAtTime(freq * 3.98, now + startOffset);

        const peak = gainScale * gainMul;
        gain.gain.setValueAtTime(0.0001, now + startOffset);
        gain.gain.linearRampToValueAtTime(peak, now + startOffset + 0.004);
        gain.gain.exponentialRampToValueAtTime(0.0001, now + startOffset + decaySec);

        overtoneGain.gain.setValueAtTime(0.0001, now + startOffset);
        overtoneGain.gain.linearRampToValueAtTime(peak * 0.16, now + startOffset + 0.002);
        overtoneGain.gain.exponentialRampToValueAtTime(0.0001, now + startOffset + decaySec * 0.22);

        osc.connect(gain);
        overtone.connect(overtoneGain);
        overtoneGain.connect(gain);
        gain.connect(ctx.destination);

        osc.start(now + startOffset);
        overtone.start(now + startOffset);
        osc.stop(now + startOffset + decaySec + 0.02);
        overtone.stop(now + startOffset + decaySec + 0.02);
      };

      switch (cue) {
        case 'start':
          scheduleNote(523.25, 0, 0.095, 0.9);
          scheduleNote(659.25, 0.045, 0.11, 0.85);
          break;
        case 'stop':
          scheduleNote(587.33, 0, 0.085, 0.85);
          scheduleNote(440.0, 0.045, 0.11, 0.75);
          break;
        case 'done':
          scheduleNote(523.25, 0, 0.11, 0.9);
          scheduleNote(783.99, 0.065, 0.17, 1.0);
          break;
        case 'cancel':
          scheduleNote(329.63, 0, 0.08, 0.8);
          scheduleNote(246.94, 0.045, 0.1, 0.7);
          break;
        case 'error':
        case 'agent_error':
          scheduleNote(261.63, 0, 0.09, 0.85);
          scheduleNote(220.0, 0.075, 0.12, 0.85);
          break;
        case 'agent_reply':
          scheduleNote(587.33, 0, 0.11, 0.85);
          scheduleNote(880.0, 0.07, 0.18, 0.95);
          break;
        case 'approval_request':
          scheduleNote(659.25, 0, 0.1, 0.9);
          scheduleNote(987.77, 0.08, 0.2, 0.95);
          break;
      }
    } catch {
      // Ignore Web Audio autoplay or headless environment errors in mock preview
    }
  }

  public async openMainFromTray(targetScreen?: ScreenId): Promise<void> {
    if (targetScreen) {
      await this.navigate(targetScreen);
    }
  }

  public async getDictationShortcutStatus(): Promise<DictationShortcutStatus> {
    return Promise.resolve({
      backend: 'system',
      active: this.systemShortcutBound,
      manualSnippet: '',
      detail: this.systemShortcutBound
        ? 'Active system-wide'
        : 'Click Register system shortcut to bind globally',
    });
  }

  public async bindDictationShortcut(): Promise<DictationShortcutStatus> {
    this.systemShortcutBound = true;
    this.toast('System dictation shortcut active', 'success');
    return this.getDictationShortcutStatus();
  }

  public async previewDictationHud(): Promise<void> {
    await this.triggerDictationTest('listening');
  }

  public startMicMonitor(deviceUid?: string | null): Promise<void> {
    if (this.micMonitorTimer !== null) {
      clearInterval(this.micMonitorTimer);
      this.micMonitorTimer = null;
    }
    this.micActiveDevice = deviceUid || this.snapshot.dictation.inputDeviceId || 'auto-builtin';
    this.micMonitorTick = 0;
    const emitSample = () => {
      this.micMonitorTick += 1;
      const wave = Math.max(0, Math.sin(this.micMonitorTick * 0.45));
      const speaking = wave > 0.25;
      const level = speaking ? Number((0.18 + wave * 0.52).toFixed(3)) : 0.02;
      const peak = speaking ? Number(Math.min(1, level + 0.14).toFixed(3)) : 0.04;
      const dbfs = speaking ? Math.round(-40 + level * 32) : -68;
      const sample = {
        level,
        peak,
        dbfs,
        speaking,
        device: this.micActiveDevice,
      };
      this.lastMicSample = sample;
      for (const fn of this.micLevelListeners) {
        fn(sample);
      }
    };
    emitSample();
    this.micMonitorTimer = setInterval(emitSample, 80);
    return Promise.resolve();
  }

  public stopMicMonitor(): Promise<void> {
    if (this.micMonitorTimer !== null) {
      clearInterval(this.micMonitorTimer);
      this.micMonitorTimer = null;
    }
    this.lastMicSample = {
      level: 0,
      peak: 0,
      dbfs: -96,
      speaking: false,
      device: this.micActiveDevice,
    };
    for (const fn of this.micLevelListeners) {
      fn(this.lastMicSample);
    }
    return Promise.resolve();
  }

  public async getMicLevelSnapshot(): Promise<{
    readonly level: number;
    readonly peak: number;
    readonly dbfs: number;
    readonly speaking: boolean;
    readonly device: string;
  } | null> {
    return Promise.resolve(this.lastMicSample);
  }

  public onMicLevel(
    handler: (sample: {
      readonly level: number;
      readonly peak: number;
      readonly dbfs: number;
      readonly speaking: boolean;
      readonly device: string;
    }) => void,
  ): () => void {
    this.micLevelListeners.add(handler);
    return () => {
      this.micLevelListeners.delete(handler);
    };
  }

  public hermesListConversations(): Promise<readonly HermesConversationSummary[]> {
    return Promise.resolve(
      Array.from(this.chatConversations.values())
        .map((entry) => entry.summary)
        .sort((a, b) => b.updatedAtMs - a.updatedAtMs),
    );
  }

  public hermesGetConversation(conversationId: string): Promise<HermesConversationDetail> {
    const found = this.chatConversations.get(conversationId);
    if (!found) {
      return Promise.reject(new Error(`Conversation "${conversationId}" not found`));
    }
    return Promise.resolve({
      summary: found.summary,
      messages: [...found.messages],
    });
  }

  public hermesCreateConversation(
    title?: string | null,
    channel: HermesConversationChannel = 'desktop',
    options?: { readonly model?: string | null; readonly providerId?: string | null },
  ): Promise<HermesConversationDetail> {
    const nowMs = Date.now();
    const id = `conv-${nowMs}-${Math.random().toString(36).slice(2, 6)}`;
    const activeModelId = options?.model || this.snapshot.models.primaryModelId || null;
    const activeProviderId = options?.providerId || this.snapshot.models.activeProviderId || null;
    const contextWindow =
      this.snapshot.models.availableModels.find((m) => m.id === activeModelId)?.contextWindow ??
      128_000;
    const explicitTitle = title?.trim() ?? '';
    const summary: HermesConversationSummary = {
      id,
      title: explicitTitle || 'New conversation',
      channel,
      createdAtMs: nowMs,
      updatedAtMs: nowMs,
      messageCount: 0,
      lastMessagePreview: '',
      model: activeModelId,
      providerId: activeProviderId,
      titleAutoGenerated: false,
      contextUsage: {
        usedTokens: 0,
        promptTokens: 0,
        completionTokens: 0,
        contextWindow,
        remainingTokens: contextWindow,
        estimated: true,
      },
    };
    this.chatConversations.set(id, { summary, messages: [], customTitle: explicitTitle.length > 0 });
    return Promise.resolve({ summary, messages: [] });
  }

  private deriveMockAiTitle(prompt: string): string {
    const clean = prompt.replace(/https?:\/\/\S+/g, '').trim();
    if (!clean) return 'Web Research Session';
    const isCyrillic = /[а-яёА-ЯЁ]/.test(clean);
    const words = clean.split(/\s+/).filter(Boolean).slice(0, 5);
    const joined = words.join(' ').replace(/[.,!?:;]+$/, '');
    if (joined.length >= 4) {
      return joined.charAt(0).toUpperCase() + joined.slice(1, 52);
    }
    return isCyrillic ? 'Новый диалог с агентом' : 'Assistant Session';
  }

  public hermesSendMessage(
    conversationId: string | null,
    content: string,
    attachments?: readonly HermesChatAttachmentInput[],
    options?: { readonly model?: string | null; readonly providerId?: string | null },
  ): Promise<HermesConversationDetail> {
    if (this.snapshot.vm.phase !== 'Ready') {
      return Promise.reject(
        new Error('Virtual Computer is not running. Start the Virtual Computer to chat with Hermes.'),
      );
    }
    let resolvedId = conversationId;
    if (!resolvedId) {
      const nowInit = Date.now();
      resolvedId = `conv-${nowInit}-${Math.random().toString(36).slice(2, 6)}`;
      const modelInit = options?.model || this.snapshot.models.primaryModelId || null;
      const providerInit = options?.providerId || this.snapshot.models.activeProviderId || null;
      const winInit =
        this.snapshot.models.availableModels.find((m) => m.id === modelInit)?.contextWindow ??
        128_000;
      this.chatConversations.set(resolvedId, {
        summary: {
          id: resolvedId,
          title: 'New conversation',
          channel: 'desktop',
          createdAtMs: nowInit,
          updatedAtMs: nowInit,
          messageCount: 0,
          lastMessagePreview: '',
          model: modelInit,
          providerId: providerInit,
          titleAutoGenerated: false,
          contextUsage: {
            usedTokens: 0,
            promptTokens: 0,
            completionTokens: 0,
            contextWindow: winInit,
            remainingTokens: winInit,
            estimated: true,
          },
        },
        messages: [],
        customTitle: false,
      });
    }
    const targetConvId = resolvedId;
    const entry = this.chatConversations.get(targetConvId);
    if (!entry) {
      return Promise.reject(new Error(`Conversation "${targetConvId}" not found`));
    }
    const clean = content.trim();
    const attachmentList: HermesChatAttachmentSummary[] = (attachments ?? []).map((att) => ({
      id: att.id,
      name: att.name,
      mimeType: att.mimeType,
      sizeBytes: att.sizeBytes,
      kind: att.kind,
      previewDataUrl: att.previewDataUrl ?? null,
    }));
    if (!clean && attachmentList.length === 0) {
      return Promise.resolve({ summary: entry.summary, messages: [...entry.messages] });
    }
    if (this.chatStreamTimers.has(targetConvId)) {
      const existingQueue = this.chatPendingQueues.get(targetConvId) ?? [];
      if (existingQueue.length >= 20) {
        return Promise.reject(new Error('Message queue is full (max 20 messages).'));
      }
      this.enqueueMockChatTurn(targetConvId, clean, attachments ?? [], 'chat');
      return Promise.resolve({
        summary: entry.summary,
        messages: [...entry.messages],
        queued: true,
      });
    }
    return Promise.resolve(this.startMockChatTurn(targetConvId, clean, attachments ?? []));
  }

  private getMockQueuedDtos(conversationId: string): readonly HermesQueuedMessage[] {
    return (this.chatPendingQueues.get(conversationId) ?? []).map((item) => ({
      id: item.id,
      conversationId: item.conversationId,
      prompt: item.prompt,
      attachmentCount: item.attachments.length,
      source: item.source,
      createdAtMs: item.createdAtMs,
    }));
  }

  private notifyChatQueueUpdated(conversationId: string): void {
    const items = this.getMockQueuedDtos(conversationId);
    for (const fn of this.chatQueueListeners) {
      fn({ conversationId, items });
    }
  }

  private enqueueMockChatTurn(
    conversationId: string,
    prompt: string,
    attachments: readonly HermesChatAttachmentInput[],
    source: 'voice' | 'chat',
  ): number {
    const list = this.chatPendingQueues.get(conversationId) ?? [];
    list.push({
      id: `q-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
      conversationId,
      prompt,
      attachments: [...attachments],
      source,
      createdAtMs: Date.now(),
    });
    this.chatPendingQueues.set(conversationId, list);
    this.notifyChatQueueUpdated(conversationId);
    return list.length;
  }

  private startMockChatTurn(
    targetConvId: string,
    clean: string,
    attachments: readonly HermesChatAttachmentInput[],
  ): HermesConversationDetail {
    const entry = this.chatConversations.get(targetConvId);
    if (!entry) {
      throw new Error(`Conversation "${targetConvId}" not found`);
    }
    const attachmentList: HermesChatAttachmentSummary[] = attachments.map((att) => ({
      id: att.id,
      name: att.name,
      mimeType: att.mimeType,
      sizeBytes: att.sizeBytes,
      kind: att.kind,
      previewDataUrl: att.previewDataUrl ?? null,
    }));
    const isFirstTurn = entry.messages.length === 0;
    const nowMs = Date.now();
    const userMsg: HermesChatMessage = {
      id: `msg-u-${nowMs}`,
      role: 'user',
      content: clean || `[${attachmentList.length} attachment(s)]`,
      createdAtMs: nowMs,
      status: 'complete',
      ...(attachmentList.length > 0 ? { attachments: attachmentList } : {}),
    };
    const assistantId = `msg-a-${nowMs + 1}`;
    const modelId = this.snapshot.models.primaryModelId || null;
    const providerId =
      this.snapshot.models.availableModels.find((m) => m.id === modelId)?.providerId ??
      this.snapshot.models.activeProviderId ??
      null;
    const contextWindow =
      this.snapshot.models.availableModels.find((m) => m.id === modelId)?.contextWindow ?? 128_000;

    const lower = clean.toLowerCase();
    const wantsCompact = /^\/compact(?:\s|$)/i.test(clean);
    const wantsWeb =
      lower.includes('http://') ||
      lower.includes('https://') ||
      lower.includes('webfetch') ||
      lower.includes('web_fetch') ||
      lower.includes('search') ||
      lower.includes('web') ||
      lower.includes('найди') ||
      lower.includes('поищи') ||
      lower.includes('сайт');
    const wantsTelegram =
      lower.includes('telegram') ||
      lower.includes('телеграм') ||
      lower.includes('чат') ||
      lower.includes('сообщени');

    const slowStreamQuery =
      typeof window !== 'undefined' &&
      new URLSearchParams(window.location.search).get('slowStream') === '1';
    const wantsSlowDemo =
      slowStreamQuery ||
      lower.includes('slow') ||
      lower.includes('медлен') ||
      lower.includes('анимац') ||
      lower.includes('стрим');

    let plannedTool: HermesToolInvocation | null = null;
    let replyChunks: string[];
    let chunkIntervalMs = 60;

    if (wantsSlowDemo && !wantsCompact) {
      chunkIntervalMs = 420;
      const promptEcho = clean.slice(0, 60);
      replyChunks = [
        `### Ответ на: «${promptEcho || 'Запрос'}»\n\n`,
        'Сейчас модель имитирует **медленный и рваный стрим**: каждый чанк приходит раз в 420 мс крупными кусками по 50–80 символов, ',
        'но благодаря адаптивному буферу на `requestAnimationFrame` текст появляется мягко и ровно без рывков.\n\n',
        '- Уже завершённые абзацы замораживаются и не перепарсиваются на каждом кадре.\n',
        '- Новые сообщения, отправленные во время генерации, встают в **очередь** и уходят следом автоматически.\n',
        '- При `done: true` хвост быстро допечатывается за ~150 мс.\n\n',
        '```ts\nconst charsPerSec = active ? 32 + backlog * 5.5 : Math.max(160, backlog * 9.0);\n```\n\n',
        'Даже на длинном Markdown-ответе с кодом нагрузка на CPU остаётся минимальной и ничего не лагает.',
      ];
    } else if (wantsCompact) {
      const isRuLocale = this.snapshot.locale === 'ru';
      plannedTool = {
        id: `compact-${nowMs}`,
        toolName: 'context_compact',
        displayName: 'Context Compaction',
        source: 'dictator_liberated_mcp',
        mcpServer: 'dictator_liberated_host_bridge',
        status: 'running',
        startedAtMs: nowMs + 10,
        summary: isRuLocale
          ? 'Суммаризация истории и освобождение токенов…'
          : 'Summarizing history & freeing context…',
      };
      replyChunks = isRuLocale
        ? [
            'Контекст диалога сжат. ',
            'Сохранены ключевые решения, активные задачи и правила работы; ',
            'освобождено место в окне контекста для дальнейшей работы.',
          ]
        : [
            'Conversation context compacted. ',
            'Key decisions, active tasks, and preferences were preserved ',
            'while freeing context window space.',
          ];
    } else if (wantsTelegram && !(this.snapshot.mtproto.aiToolsEnabled ?? true)) {
      plannedTool = {
        id: `tool-${nowMs}`,
        toolName: 'telegram_list_dialogs',
        displayName: 'Telegram List Dialogs',
        source: 'dictator_liberated_mcp',
        mcpServer: 'dictator_liberated_host_bridge',
        status: 'error',
        startedAtMs: nowMs + 10,
        finishedAtMs: nowMs + 40,
        summary: 'Personal Telegram AI tools are paused by user setting',
        isError: true,
      };
      replyChunks = [
        'Personal Telegram AI tools are currently paused. ',
        'Enable the switch in Messaging settings to restore telegram_* tools.',
      ];
    } else if (wantsTelegram && this.snapshot.mtproto.authStep === 'connected') {
      plannedTool = {
        id: `tool-${nowMs}`,
        toolName: 'telegram_list_dialogs',
        displayName: 'Telegram List Dialogs',
        source: 'dictator_liberated_mcp',
        mcpServer: 'dictator_liberated_host_bridge',
        status: 'running',
        startedAtMs: nowMs + 10,
        summary: 'Reading personal Telegram dialogs via Dictator MCP…',
      };
      replyChunks = [
        'Checked personal Telegram via Dictator MCP: ',
        '3 active threads found, ',
        'no urgent action items missed.',
      ];
    } else if (wantsWeb) {
      plannedTool = {
        id: `tool-${nowMs}`,
        toolName: 'web_fetch',
        displayName: 'Web Fetch',
        source: 'dictator_liberated_mcp',
        mcpServer: 'dictator_liberated_host_bridge',
        status: 'running',
        startedAtMs: nowMs + 10,
        summary: 'Fetching & sanitizing web content via Dictator MCP…',
      };
      replyChunks = [
        'Fetched live web data via Dictator MCP (`web_fetch`): ',
        'content verified and ',
        'summarized cleanly.',
      ];
    } else if (attachmentList.length > 0 || lower.includes('file') || lower.includes('файл') || lower.includes('code')) {
      plannedTool = {
        id: `tool-${nowMs}`,
        toolName: 'read_file',
        displayName: 'Read File',
        source: 'standard',
        mcpServer: null,
        status: 'running',
        startedAtMs: nowMs + 10,
        summary: `Inspecting ${attachmentList[0]?.name ?? 'workspace files'}…`,
      };
      replyChunks = [
        'Inspected ',
        attachmentList.length > 0
          ? `${attachmentList.length} attached item(s) `
          : 'workspace files ',
        'and prepared a summary. ',
        'Done!',
      ];
    } else {
      replyChunks = ['Got it — ', 'working on ', `"${clean.slice(0, 48)}". `, 'Done!'];
    }

    const assistantMsg: HermesChatMessage = {
      id: assistantId,
      role: 'assistant',
      content: '',
      createdAtMs: nowMs + 1,
      model: modelId,
      status: 'streaming',
      ...(plannedTool ? { toolInvocations: [plannedTool] } : {}),
    };
    entry.messages = [...entry.messages, userMsg, assistantMsg];
    entry.summary = {
      ...entry.summary,
      updatedAtMs: nowMs,
      messageCount: entry.messages.length,
      lastMessagePreview: (clean || attachmentList.map((a) => a.name).join(', ')).slice(0, 80),
      model: modelId,
      providerId,
    };

    const existingTimer = this.chatStreamTimers.get(targetConvId);
    if (existingTimer) {
      clearInterval(existingTimer);
    }

    if (plannedTool) {
      for (const fn of this.chatStreamListeners) {
        fn({
          conversationId: targetConvId,
          messageId: assistantId,
          delta: '',
          done: false,
          toolInvocation: plannedTool,
        });
      }
    }

    let idx = 0;
    let compactWarmupTicks = wantsCompact ? 12 : 0;
    const prevUsedBeforeTurn = entry.summary.contextUsage?.usedTokens ?? 4_820;
    const formatK = (n: number): string =>
      n >= 1000 ? `${(n / 1000).toFixed(1)}K` : String(n);

    const timer = setInterval(() => {
      const target = this.chatConversations.get(targetConvId);
      if (!target) {
        clearInterval(timer);
        this.chatStreamTimers.delete(targetConvId);
        return;
      }
      if (compactWarmupTicks > 0) {
        compactWarmupTicks -= 1;
        return;
      }
      if (idx < replyChunks.length) {
        const delta = replyChunks[idx] ?? '';
        idx += 1;
        const compactAfterEst = Math.max(420, Math.min(3_200, Math.round(prevUsedBeforeTurn * 0.25)));
        const completedTool =
          idx === 1 && plannedTool && plannedTool.status === 'running'
            ? {
                ...plannedTool,
                status: 'completed' as const,
                finishedAtMs: Date.now(),
                summary:
                  plannedTool.toolName === 'context_compact'
                    ? `${formatK(prevUsedBeforeTurn)} → ${formatK(compactAfterEst)}`
                    : plannedTool.toolName === 'web_fetch'
                      ? 'Fetched & fenced external content (200 OK)'
                      : plannedTool.toolName === 'telegram_list_dialogs'
                        ? 'Listed 3 dialogs via Dictator MCP'
                        : 'Inspection complete',
              }
            : null;
        target.messages = target.messages.map((m) =>
          m.id === assistantId
            ? {
                ...m,
                content: m.content + delta,
                ...(completedTool ? { toolInvocations: [completedTool] } : {}),
              }
            : m,
        );
        for (const fn of this.chatStreamListeners) {
          fn({
            conversationId: targetConvId,
            messageId: assistantId,
            delta,
            done: false,
            ...(completedTool ? { toolInvocation: completedTool } : {}),
          });
        }
      } else {
        clearInterval(timer);
        this.chatStreamTimers.delete(targetConvId);
        const fullText = target.messages.find((m) => m.id === assistantId)?.content ?? '';
        const prevUsed = target.summary.contextUsage?.usedTokens ?? 0;
        const promptTokens = Math.max(24, Math.ceil((clean.length + attachmentList.length * 320) / 4));
        const completionTokens = Math.max(16, Math.ceil(fullText.length / 4));
        const usedTokens = wantsCompact
          ? Math.max(420, Math.min(3_200, Math.round(prevUsedBeforeTurn * 0.25)))
          : Math.min(contextWindow, prevUsed + promptTokens + completionTokens);
        const contextUsage: HermesContextUsage = {
          usedTokens,
          promptTokens,
          completionTokens,
          contextWindow,
          remainingTokens: Math.max(0, contextWindow - usedTokens),
          estimated: false,
        };
        const shouldAutoTitle =
          isFirstTurn &&
          !target.customTitle &&
          !target.summary.titleAutoGenerated &&
          (target.summary.title === 'New conversation' || target.summary.title === 'New chat');
        const generatedTitle = shouldAutoTitle ? this.deriveMockAiTitle(clean) : null;

        target.messages = target.messages.map((m) =>
          m.id === assistantId ? { ...m, status: 'complete' } : m,
        );
        target.summary = {
          ...target.summary,
          ...(generatedTitle ? { title: generatedTitle, titleAutoGenerated: true } : {}),
          updatedAtMs: Date.now(),
          lastMessagePreview: fullText.slice(0, 80),
          contextUsage,
        };
        for (const fn of this.chatStreamListeners) {
          fn({
            conversationId: targetConvId,
            messageId: assistantId,
            delta: '',
            done: true,
            contextUsage,
            ...(generatedTitle ? { title: generatedTitle } : {}),
          });
        }
        if (generatedTitle) {
          this.notifyChatConversationsUpdated(targetConvId);
        }
        const pending = this.chatPendingQueues.get(targetConvId);
        if (pending && pending.length > 0) {
          const nextQueued = pending.shift();
          if (pending.length === 0) {
            this.chatPendingQueues.delete(targetConvId);
          }
          this.notifyChatQueueUpdated(targetConvId);
          if (nextQueued) {
            setTimeout(() => {
              if (!this.chatConversations.has(targetConvId) || this.chatStreamTimers.has(targetConvId)) {
                return;
              }
              this.startMockChatTurn(targetConvId, nextQueued.prompt, nextQueued.attachments);
              this.notifyChatConversationsUpdated(targetConvId);
            }, 80);
          }
        }
      }
    }, chunkIntervalMs);
    this.chatStreamTimers.set(targetConvId, timer);

    return { summary: entry.summary, messages: [...entry.messages] };
  }

  public hermesCancelMessage(conversationId: string): Promise<void> {
    const timer = this.chatStreamTimers.get(conversationId);
    if (timer) {
      clearInterval(timer);
      this.chatStreamTimers.delete(conversationId);
    }
    const entry = this.chatConversations.get(conversationId);
    if (entry) {
      const streamingMsg = entry.messages.find((m) => m.status === 'streaming');
      entry.messages = entry.messages.map((m) =>
        m.status === 'streaming' ? { ...m, status: 'cancelled' } : m,
      );
      if (streamingMsg) {
        for (const fn of this.chatStreamListeners) {
          fn({
            conversationId,
            messageId: streamingMsg.id,
            delta: '',
            done: true,
            cancelled: true,
          });
        }
      }
    }
    return Promise.resolve();
  }

  public hermesRenameConversation(
    conversationId: string,
    title: string,
  ): Promise<HermesConversationSummary> {
    const entry = this.chatConversations.get(conversationId);
    if (!entry) {
      return Promise.reject(new Error(`Conversation "${conversationId}" not found`));
    }
    const trimmed = title.trim();
    if (trimmed) {
      entry.customTitle = true;
      entry.summary = {
        ...entry.summary,
        title: trimmed,
        titleAutoGenerated: false,
        updatedAtMs: Date.now(),
      };
    } else {
      entry.summary = {
        ...entry.summary,
        updatedAtMs: Date.now(),
      };
    }
    return Promise.resolve(entry.summary);
  }

  public hermesSetConversationWorkdir(
    conversationId: string,
    workingDir: string | null,
  ): Promise<HermesConversationSummary> {
    const entry = this.chatConversations.get(conversationId);
    if (!entry) {
      return Promise.reject(new Error(`Conversation "${conversationId}" not found`));
    }
    const clean = workingDir?.trim() || null;
    entry.summary = {
      ...entry.summary,
      workingDir: clean === '/home/dictator-liberated' ? null : clean,
      updatedAtMs: Date.now(),
    };
    return Promise.resolve(entry.summary);
  }

  public hermesSetConversationModel(
    conversationId: string,
    providerId: string,
    model: string,
  ): Promise<HermesConversationSummary> {
    const entry = this.chatConversations.get(conversationId);
    if (!entry) {
      return Promise.reject(new Error(`Conversation "${conversationId}" not found`));
    }
    entry.summary = {
      ...entry.summary,
      providerId: providerId.trim() || entry.summary.providerId || null,
      model: model.trim() || entry.summary.model || null,
      updatedAtMs: Date.now(),
    };
    this.notifyChatConversationsUpdated(conversationId);
    return Promise.resolve(entry.summary);
  }

  public hermesDeleteConversation(conversationId: string): Promise<void> {
    const timer = this.chatStreamTimers.get(conversationId);
    if (timer) {
      clearInterval(timer);
      this.chatStreamTimers.delete(conversationId);
    }
    this.chatPendingQueues.delete(conversationId);
    this.notifyChatQueueUpdated(conversationId);
    this.chatConversations.delete(conversationId);
    return Promise.resolve();
  }

  public hermesGenerateConversationTitle(
    conversationId: string,
  ): Promise<HermesConversationSummary> {
    const entry = this.chatConversations.get(conversationId);
    if (!entry) {
      return Promise.reject(new Error(`Conversation "${conversationId}" not found`));
    }
    if (entry.customTitle) {
      return Promise.resolve(entry.summary);
    }
    const firstUser = entry.messages.find((m) => m.role === 'user');
    const title = firstUser
      ? this.deriveMockAiTitle(firstUser.content)
      : entry.summary.title;
    entry.summary = {
      ...entry.summary,
      title,
      titleAutoGenerated: true,
      updatedAtMs: Date.now(),
    };
    this.notifyChatConversationsUpdated(conversationId);
    return Promise.resolve(entry.summary);
  }

  public hermesListSlashCommands(): Promise<readonly SlashCommandDescriptor[]> {
    const isRu = this.snapshot.locale === 'ru';
    const baseCommands: readonly SlashCommandDescriptor[] = [
      {
        command: 'help',
        description: isRu ? 'Показать все доступные команды' : 'Show all available commands',
        category: 'harness',
        fromPlugin: false,
        localOnly: true,
      },
      {
        command: 'status',
        description: isRu ? 'Состояние ВМ, модели и инструментов' : 'Show VM, model & tools status',
        category: 'harness',
        fromPlugin: false,
        localOnly: true,
      },
      {
        command: 'new',
        description: isRu ? 'Начать новый чат' : 'Start a new conversation',
        category: 'harness',
        fromPlugin: false,
        localOnly: true,
      },
      {
        command: 'clear',
        description: isRu ? 'Очистить сообщения текущего чата' : 'Clear messages in current chat',
        category: 'harness',
        fromPlugin: false,
        localOnly: true,
      },
      {
        command: 'title',
        usageHint: '<title>',
        description: isRu ? 'Задать или обновить AI-заголовок чата' : 'Set or refresh AI chat title',
        category: 'harness',
        fromPlugin: false,
        localOnly: true,
      },
      {
        command: 'models',
        description: isRu ? 'Показать подключённые модели и провайдеров' : 'List connected models and providers',
        category: 'harness',
        fromPlugin: false,
        localOnly: true,
      },
      {
        command: 'model',
        usageHint: '<model-id>',
        description: isRu ? 'Переключить основную AI-модель' : 'Switch primary AI model',
        category: 'hermes',
        fromPlugin: false,
        localOnly: true,
      },
      {
        command: 'effort',
        usageHint: '<low|medium|high|max>',
        description: isRu ? 'Изменить глубину рассуждений модели' : 'Adjust reasoning effort level',
        category: 'hermes',
        fromPlugin: false,
        localOnly: true,
      },
      {
        command: 'compact',
        description: isRu ? 'Сжать историю контекста диалога' : 'Compact conversation context history',
        category: 'hermes',
        fromPlugin: false,
        localOnly: false,
      },
      {
        command: 'plan',
        usageHint: '<task>',
        description: isRu ? 'Составить пошаговый план без изменений' : 'Draft a read-only execution plan',
        category: 'hermes',
        fromPlugin: false,
        localOnly: false,
      },
      {
        command: 'goal',
        usageHint: '<objective>',
        description: isRu ? 'Запустить многошаговую цель с лимитом ходов' : 'Start a bounded multi-step goal session',
        category: 'hermes',
        fromPlugin: false,
        localOnly: false,
      },
      {
        command: 'loop',
        usageHint: '<interval> <prompt>',
        description: isRu ? 'Запланировать повторяющуюся проверку' : 'Schedule a recurring task loop',
        category: 'hermes',
        fromPlugin: false,
        localOnly: false,
      },
      {
        command: 'ask',
        usageHint: '<question>',
        description: isRu ? 'Быстрый вопрос без вызова инструментов' : 'Ask a direct question without tools',
        category: 'hermes',
        fromPlugin: false,
        localOnly: false,
      },
      {
        command: 'remember',
        usageHint: '<fact>',
        description: isRu ? 'Сохранить факт в локальную память' : 'Save a concise fact to local memory',
        category: 'hermes',
        fromPlugin: false,
        localOnly: false,
      },
      {
        command: 'recall',
        usageHint: '<query>',
        description: isRu ? 'Найти факты и уроки в памяти' : 'Search saved memories and lessons',
        category: 'hermes',
        fromPlugin: false,
        localOnly: false,
      },
      {
        command: 'skills',
        description: isRu ? 'Показать активные навыки и MCP-инструменты' : 'List active skills and MCP tools',
        category: 'hermes',
        fromPlugin: false,
        localOnly: true,
      },
      {
        command: 'web',
        usageHint: '<url or query>',
        description: isRu ? 'Поиск и загрузка веб-страниц через Dictator MCP' : 'Search or fetch web pages via Dictator MCP',
        category: 'harness',
        fromPlugin: false,
        localOnly: false,
      },
      {
        command: 'plugins',
        description: isRu ? 'Показать установленные плагины и MCP-серверы' : 'List installed plugins and MCP servers',
        category: 'harness',
        fromPlugin: false,
        localOnly: true,
      },
      {
        command: 'memory',
        description: isRu ? 'Статистика локальной и глубокой памяти' : 'Show local and deep memory status',
        category: 'harness',
        fromPlugin: false,
        localOnly: true,
      },
      {
        command: 'permissions',
        description: isRu ? 'Политика Telegram и разрешения' : 'Show Telegram policy & permissions',
        category: 'harness',
        fromPlugin: false,
        localOnly: true,
      },
      {
        command: 'log',
        description: isRu ? 'Последние события журнала среды' : 'Show recent harness activity log',
        category: 'harness',
        fromPlugin: false,
        localOnly: true,
      },
      {
        command: 'agents',
        description: isRu ? 'Активные подагенты и фоновые задачи' : 'List active sub-agents and background jobs',
        category: 'hermes',
        fromPlugin: false,
        localOnly: false,
      },
    ];
    return Promise.resolve(baseCommands);
  }

  public async hermesExecuteSlashCommand(
    conversationId: string | null,
    input: string,
  ): Promise<SlashCommandExecutionResult> {
    const trimmed = input.trim();
    if (!trimmed.startsWith('/')) {
      return { handled: false, localOnly: false, action: 'forward_to_agent' };
    }
    const [rawCmd = '', ...rest] = trimmed.slice(1).split(/\s+/);
    const cmd = rawCmd.toLowerCase();
    const arg = rest.join(' ').trim();

    if (cmd === 'new') {
      const created = await this.hermesCreateConversation(arg || null, 'desktop');
      this.notifyChatConversationsUpdated(created.summary.id);
      return {
        handled: true,
        localOnly: true,
        action: 'new_chat',
        conversation: created,
        replyText: `Started new chat "${created.summary.title}".`,
      };
    }

    if (cmd === 'clear') {
      const entry = conversationId ? this.chatConversations.get(conversationId) : undefined;
      if (conversationId && entry) {
        entry.messages = [];
        this.chatPendingQueues.delete(conversationId);
        this.notifyChatQueueUpdated(conversationId);
        entry.summary = {
          ...entry.summary,
          messageCount: 0,
          lastMessagePreview: '',
          contextUsage: null,
          updatedAtMs: Date.now(),
        };
        this.notifyChatConversationsUpdated(conversationId);
        return {
          handled: true,
          localOnly: true,
          action: 'clear_chat',
          conversation: { summary: entry.summary, messages: [] },
          replyText: 'Conversation messages cleared.',
        };
      }
      return { handled: true, localOnly: true, action: 'clear_chat', replyText: 'Nothing to clear.' };
    }

    if (cmd === 'title') {
      if (!conversationId) {
        return { handled: true, localOnly: true, error: 'Select or start a conversation first.' };
      }
      const summary = arg
        ? await this.hermesRenameConversation(conversationId, arg)
        : await this.hermesGenerateConversationTitle(conversationId);
      const entry = this.chatConversations.get(conversationId);
      return {
        handled: true,
        localOnly: true,
        action: 'title_updated',
        conversation: entry ? { summary, messages: [...entry.messages] } : null,
        replyText: `Title updated to "${summary.title}".`,
      };
    }

    if (cmd === 'model') {
      if (!arg) {
        return {
          handled: true,
          localOnly: true,
          action: 'reply',
          replyText: `Current model: ${this.snapshot.models.primaryModelId || '(none)'}`,
        };
      }
      await this.setModelConfig({ primaryModelId: arg });
      return {
        handled: true,
        localOnly: true,
        action: 'model_updated',
        replyText: `Switched primary model to ${arg}.`,
      };
    }

    if (cmd === 'effort') {
      const rawLevel = arg.trim().toLowerCase();
      if (!rawLevel) {
        return {
          handled: true,
          localOnly: true,
          action: 'reply',
          replyText: `Current reasoning effort: ${this.snapshot.models.reasoningEffort}. Use low, medium, high, xhigh, or default.`,
        };
      }
      if (rawLevel === 'default' || rawLevel === 'auto') {
        const activeModel = this.snapshot.models.availableModels.find(
          (m) => m.id === this.snapshot.models.primaryModelId,
        );
        const nextEffort: ReasoningEffort = activeModel?.defaultEffort ?? 'medium';
        await this.setModelConfig({ reasoningEffort: nextEffort });
        return {
          handled: true,
          localOnly: true,
          action: 'model_updated',
          replyText: `Reasoning effort reset to provider default (${nextEffort}).`,
        };
      }
      const aliasMap: Record<string, ReasoningEffort> = {
        none: 'none',
        off: 'none',
        minimal: 'minimal',
        low: 'low',
        medium: 'medium',
        high: 'high',
        xhigh: 'extra-high',
        extra_high: 'extra-high',
        'extra-high': 'extra-high',
        max: 'max',
      };
      const mapped = aliasMap[rawLevel];
      if (!mapped) {
        return {
          handled: true,
          localOnly: true,
          action: 'reply',
          replyText: `Unsupported reasoning effort '${arg}'. Use low, medium, high, xhigh, or default.`,
          error: `Unsupported reasoning effort '${arg}'`,
        };
      }
      await this.setModelConfig({ reasoningEffort: mapped });
      return {
        handled: true,
        localOnly: true,
        action: 'model_updated',
        replyText: `Reasoning effort set to ${mapped}.`,
      };
    }

    if (cmd === 'status') {
      const tools = this.getSimulatedMcpToolNames();
      return {
        handled: true,
        localOnly: true,
        action: 'reply',
        replyText:
          `VM: ${this.snapshot.vm.phase} | Provider: ${this.snapshot.models.activeProviderId ?? 'none'} | ` +
          `Model: ${this.snapshot.models.primaryModelId} | Effort: ${this.snapshot.models.reasoningEffort} | ` +
          `Dictator MCP tools (${tools.length}): ${tools.join(', ')}`,
      };
    }

    if (cmd === 'skills') {
      const tools = this.getSimulatedMcpToolNames();
      return {
        handled: true,
        localOnly: true,
        action: 'reply',
        replyText: `Active Dictator MCP tools (${tools.length}): ${tools.join(', ')}`,
      };
    }

    if (cmd === 'models') {
      const list = this.snapshot.models.availableModels
        .map((m) => `• ${m.id} (${m.providerLabel}, ${Math.round(m.contextWindow / 1000)}K ctx)`)
        .join('\n');
      return {
        handled: true,
        localOnly: true,
        action: 'reply',
        replyText: list || 'No models discovered.',
      };
    }

    if (cmd === 'help' || cmd === 'commands') {
      const all = await this.hermesListSlashCommands();
      return {
        handled: true,
        localOnly: true,
        action: 'reply',
        replyText: all.map((c) => `/${c.command}${c.usageHint ? ` ${c.usageHint}` : ''} — ${c.description}`).join('\n'),
      };
    }

    if (cmd === 'plugins') {
      const installed = this.snapshot.plugins.vmServices.filter((s) => s.installed).map((s) => s.name);
      return {
        handled: true,
        localOnly: true,
        action: 'reply',
        replyText: `Installed services: ${installed.join(', ') || 'none'}`,
      };
    }

    if (cmd === 'memory') {
      return {
        handled: true,
        localOnly: true,
        action: 'reply',
        replyText: `Saved memories: ${this.snapshot.memory.savedMemories.length} | Deep Memory facts: ${this.snapshot.memory.deepMemoryFactsCount}`,
      };
    }

    if (cmd === 'permissions') {
      return {
        handled: true,
        localOnly: true,
        action: 'reply',
        replyText: `Telegram policy: ${this.snapshot.telegramPolicy.agentInMessagingEnabled ? 'ON' : 'OFF'} | Personal Telegram AI tools: ${(this.snapshot.mtproto.aiToolsEnabled ?? true) ? 'ON' : 'PAUSED'}`,
      };
    }

    if (cmd === 'log') {
      return {
        handled: true,
        localOnly: true,
        action: 'reply',
        replyText: this.snapshot.vm.activityLines.slice(-5).join('\n') || 'No activity lines yet.',
      };
    }

    // All other Hermes/plugin commands (/plan, /goal, /loop, /ask, /web, /compact, /remember, /recall, /agents, plugins) forward to agent
    return {
      handled: false,
      localOnly: false,
      action: 'forward_to_agent',
    };
  }

  private notifyChatConversationsUpdated(conversationId: string): void {
    for (const fn of this.chatUpdatedListeners) {
      fn({ conversationId });
    }
  }

  public onChatStream(listener: (event: HermesChatStreamEvent) => void): () => void {
    this.chatStreamListeners.add(listener);
    return () => {
      this.chatStreamListeners.delete(listener);
    };
  }

  public onChatConversationsUpdated(
    listener: (event: { readonly conversationId: string; readonly channel?: string }) => void,
  ): () => void {
    this.chatUpdatedListeners.add(listener);
    return () => {
      this.chatUpdatedListeners.delete(listener);
    };
  }

  public onVoiceDispatched(
    listener: (event: BridgeEventMap['dictator-liberated://voice-dispatched']) => void,
  ): () => void {
    return this.subscribe('dictator-liberated://voice-dispatched', listener);
  }

  public onLiveTranscript(
    listener: (event: BridgeEventMap['dictator-liberated://live-transcript']) => void,
  ): () => void {
    return this.subscribe('dictator-liberated://live-transcript', listener);
  }

  public onChatInsertDraft(
    listener: (event: BridgeEventMap['dictator-liberated://chat-insert-draft']) => void,
  ): () => void {
    return this.subscribe('dictator-liberated://chat-insert-draft', listener);
  }

  public hermesGetQueuedMessages(conversationId: string): Promise<readonly HermesQueuedMessage[]> {
    return Promise.resolve(this.getMockQueuedDtos(conversationId));
  }

  public hermesRemoveQueuedMessage(
    conversationId: string,
    queueId: string,
  ): Promise<readonly HermesQueuedMessage[]> {
    const list = this.chatPendingQueues.get(conversationId);
    if (list) {
      const next = list.filter((item) => item.id !== queueId);
      if (next.length === 0) {
        this.chatPendingQueues.delete(conversationId);
      } else {
        this.chatPendingQueues.set(conversationId, next);
      }
    }
    this.notifyChatQueueUpdated(conversationId);
    return Promise.resolve(this.getMockQueuedDtos(conversationId));
  }

  public hermesClearQueuedMessages(conversationId: string): Promise<readonly HermesQueuedMessage[]> {
    this.chatPendingQueues.delete(conversationId);
    this.notifyChatQueueUpdated(conversationId);
    return Promise.resolve([]);
  }

  public hermesDrainQueuedMessages(
    conversationId: string,
    queueId?: string | null,
  ): Promise<readonly HermesQueuedMessage[]> {
    if (this.chatStreamTimers.has(conversationId) || !this.chatConversations.has(conversationId)) {
      return Promise.resolve(this.getMockQueuedDtos(conversationId));
    }
    const list = this.chatPendingQueues.get(conversationId);
    if (!list || list.length === 0) {
      return Promise.resolve([]);
    }
    const idx =
      queueId && queueId.trim().length > 0
        ? list.findIndex((item) => item.id === queueId.trim())
        : 0;
    if (idx < 0) {
      return Promise.resolve(this.getMockQueuedDtos(conversationId));
    }
    const [nextItem] = list.splice(idx, 1);
    if (list.length === 0) {
      this.chatPendingQueues.delete(conversationId);
    }
    this.notifyChatQueueUpdated(conversationId);
    if (nextItem) {
      this.startMockChatTurn(conversationId, nextItem.prompt, nextItem.attachments);
      this.notifyChatConversationsUpdated(conversationId);
    }
    return Promise.resolve(this.getMockQueuedDtos(conversationId));
  }

  public onChatQueueUpdated(
    listener: (event: HermesChatQueueUpdatedEvent) => void,
  ): () => void {
    this.chatQueueListeners.add(listener);
    return () => {
      this.chatQueueListeners.delete(listener);
    };
  }

  public async grantPermission(target: 'microphone' | 'accessibility' | 'speech'): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        dictation: {
          ...prev.dictation,
          microphoneStatus: target === 'microphone' ? 'granted' : prev.dictation.microphoneStatus,
          accessibilityStatus: target === 'accessibility' ? 'granted' : prev.dictation.accessibilityStatus,
          speechPermissionStatus: target === 'speech' ? 'granted' : prev.dictation.speechPermissionStatus,
        },
        hostDesktop: {
          ...prev.hostDesktop,
          accessibilityGranted:
            target === 'accessibility' ? true : prev.hostDesktop.accessibilityGranted,
        },
      })),
    );
  }

  public async repairStalePermission(): Promise<AppSnapshot> {
    this.toast('Reset stale OS accessibility permission entry', 'success');
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        dictation: {
          ...prev.dictation,
          accessibilityStatus: 'granted',
          tapWatchdogInterrupted: false,
        },
      })),
    );
  }

  public async triggerDictationTest(phase: AppSnapshot['dictation']['hudPreviewPhase']): Promise<AppSnapshot> {
    const next = this.commit((prev) => ({
      ...prev,
      dictation: {
        ...prev.dictation,
        hudPreviewPhase: phase,
        hudPreviewNoticeKind: phase === 'insertion' ? 'copy-only' : null,
      },
      activeStates: { ...prev.activeStates, 'screen-hud': phase },
    }));
    this.emit('dictation://hud-state', {
      phase,
      rmsLevel: next.dictation.hudPreviewRms,
      peakLevel: 0.78,
      committedText: next.dictation.hudPreviewCommitted,
      volatileText: next.dictation.hudPreviewVolatile,
      rtl: isRtlLocale(next.locale),
      noticeKind: next.dictation.hudPreviewNoticeKind,
      animStyle: next.dictation.processingStyle,
    });
    return Promise.resolve(next);
  }

  public async checkUpdates(): Promise<AppSnapshot> {
    this.toast('Appcast checked: v2.4.1 (Build 1048) available', 'info');
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        updates: {
          ...prev.updates,
          agentUpdateAvailable: 'v1.9.5',
          appUpdateAvailable: '2.4.1',
          appUpdateBuild: 1048,
          lastCheckedLabel: 'just now',
        },
        activeStates: { ...prev.activeStates, 'screen-updates': 'update-available' },
      })),
    );
  }

  public async installAppUpdate(): Promise<AppSnapshot> {
    this.toast('Verified DSA-SHA1 + Ed25519 signature; staged v2.4.1 for restart', 'success');
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        updates: {
          ...prev.updates,
          downloadProgressPercent: 100,
          verifyingSignatures: false,
          stagedReadyToRestart: true,
        },
        activeStates: { ...prev.activeStates, 'screen-updates': 'ready-restart' },
      })),
    );
  }

  public async triggerAgentUpdate(): Promise<AppSnapshot> {
    this.toast('Agent runtime updated to v1.9.5 with CoW restore point', 'success');
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        updates: {
          ...prev.updates,
          agentVersion: prev.updates.agentUpdateAvailable ?? 'v1.9.5',
          agentUpdateAvailable: null,
        },
        activeStates: { ...prev.activeStates, 'screen-updates': 'up-to-date' },
      })),
    );
  }

  public async setUpdatePrefs(patch: {
    nightlyAutoAgentUpdate?: boolean;
    autoInstallAppUpdates?: boolean;
  }): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        updates: { ...prev.updates, ...patch },
      })),
    );
  }

  public async exportDiagnosticsBundle(): Promise<AppSnapshot> {
    const outPath = '/tmp/dictator-liberated-diagnostics-20261205.zip';
    this.toast(`Exported redacted 0600 diagnostics bundle: ${outPath}`, 'success');
    return Promise.resolve(
      this.commit((prev) => ({ ...prev, lastDiagnosticsExportPath: outPath })),
    );
  }

  public async setSetupLabScenario(scenario: SetupLabScenarioId): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => {
        switch (scenario) {
          case 'fresh-unpaired':
            return {
              ...prev,
              setupLabScenario: scenario,
              vm: { ...prev.vm, phase: 'NotProvisioned' },
              models: { ...prev.models, activeProviderId: null },
              botFather: {
                ...prev.botFather,
                tokenConfigured: false,
                pairingSeal: 'Unpaired',
                pairedOwnerHandle: null,
              },
              activeStates: { ...prev.activeStates, 'screen-home': 'fresh' },
            };
          case 'pairing-waiting':
            return {
              ...prev,
              setupLabScenario: scenario,
              botFather: {
                ...prev.botFather,
                tokenConfigured: true,
                pairingSeal: 'Unpaired',
                pairingCode: 'K7MX-9QRT',
                pairingCodeExpiresInSec: 582,
              },
              activeStates: { ...prev.activeStates, 'screen-home': 'step2-pairing' },
            };
          case 'model-signed-out':
            return {
              ...prev,
              setupLabScenario: scenario,
              models: { ...prev.models, activeProviderId: null },
              activeStates: { ...prev.activeStates, 'screen-home': 'step1-ai' },
            };
          case 'provisioning-golden':
            return {
              ...prev,
              setupLabScenario: scenario,
              vm: { ...prev.vm, phase: 'Provisioning' },
              provisioning: {
                ...prev.provisioning,
                active: true,
                progressFraction: 0.64,
                currentStep: 5,
                etaSeconds: 102,
              },
              activeStates: { ...prev.activeStates, 'screen-home': 'step2-pairing' },
            };
          case 'tamper-detected':
            return {
              ...prev,
              setupLabScenario: scenario,
              telegramPolicy: {
                ...prev.telegramPolicy,
                tamperDiff: {
                  detected: true,
                  timestampIso: '2026-12-05T09:50:12Z',
                  reason: 'Policy changed outside harness; loosening edits quarantined.',
                  quarantinedBackupPath: 'telegram_policy.json.rejected.1733392212',
                  diffLines: [
                    '--- Sealed Baseline (OS Secret Vault)',
                    '+++ Quarantined File (Disk)',
                    '- Full Access Mode: disabled',
                    '+ Full Access Mode: enabled   [REJECTED BY MEET-SEMILATTICE]',
                  ],
                },
              },
              activeStates: { ...prev.activeStates, 'screen-messaging': 'tamper-seal' },
            };
          case 'vm-boot-failed':
            return {
              ...prev,
              setupLabScenario: scenario,
              vm: { ...prev.vm, phase: 'Failed' },
              incidents: [
                {
                  id: 'inc-boot-fail',
                  title: 'VM Boot Halted (4 consecutive timeouts)',
                  detail: 'Pre-reset snapshot rotation attempted; check host KVM permissions.',
                  severity: 'critical',
                  count: 2,
                  firstSeenIso: '2026-12-05T09:55:00Z',
                  lastSeenIso: '2026-12-05T10:01:00Z',
                  resolved: false,
                },
              ],
              activeStates: { ...prev.activeStates, 'screen-home': 'error-recovery' },
            };
          case 'ready-healthy':
          default: {
            const fresh = createInitialSnapshot();
            return {
              ...fresh,
              activeScreen: prev.activeScreen,
              locale: prev.locale,
              themeMode: prev.themeMode,
              motionPreference: prev.motionPreference,
              reducedMotion: prev.reducedMotion,
              setupLabScenario: 'ready-healthy',
            };
          }
        }
      }),
    );
  }

  public async setSetupLabSpeed(speed: 1 | 5 | 20): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({ ...prev, setupLabSpeed: speed })),
    );
  }

  public async fetchProviderModels(
    providerId?: string,
    _baseUrl?: string,
    _apiKey?: string,
  ): Promise<AppSnapshot> {
    if (!providerId) {
      return Promise.resolve(this.snapshot);
    }
    const targetAcc = this.snapshot.models.accounts.find((a) => a.id === providerId);
    if (!targetAcc || (!targetAcc.connected && targetAcc.authMethod !== 'local-loopback')) {
      return Promise.resolve(this.snapshot);
    }
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        models: {
          ...prev.models,
          modelsFetchError: null,
        },
      })),
    );
  }

  public async completeOobe(): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        oobe: { showOnLaunch: false, completed: true, skipped: false },
      })),
    );
  }

  public async skipOobe(): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        oobe: { ...prev.oobe, showOnLaunch: false, skipped: true },
      })),
    );
  }

  public async reopenOobe(): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        oobe: { ...prev.oobe, showOnLaunch: true },
        models: {
          ...prev.models,
          modelsFetchError: prev.models.accounts.some((a) => a.connected)
            ? prev.models.modelsFetchError
            : null,
        },
      })),
    );
  }

  public async removePlugin(addonId: string): Promise<AppSnapshot> {
    if (addonId === 'toolbox' || addonId === 'deep-memory') {
      return Promise.reject(new Error('Built-in core VM add-on cannot be removed.'));
    }
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        plugins: {
          ...prev.plugins,
          vmAddons: prev.plugins.vmAddons.map((a) =>
            a.id === addonId && !a.required ? { ...a, installed: false } : a,
          ),
        },
      })),
    );
  }

  public async removeMcpServer(id: string): Promise<AppSnapshot> {
    return Promise.resolve(
      this.commit((prev) => ({
        ...prev,
        plugins: {
          ...prev.plugins,
          hostMcpServers: prev.plugins.hostMcpServers.filter((s) => s.id !== id),
        },
      })),
    );
  }

  public async exportTelegramActivityLog(): Promise<string> {
    return Promise.resolve(
      this.snapshot.telegramActivity.map((item) => JSON.stringify(item)).join('\n'),
    );
  }

  private buildMockAgentProfileFiles(): AgentProfileFiles {
    const profileDir = '~/.dictator-liberated/agent';
    return {
      profileDir,
      files: [
        {
          id: 'soul',
          fileName: 'SOUL.md',
          path: `${profileDir}/SOUL.md`,
          exists: true,
          sizeBytes: 642,
          updatedAt: '2026-12-06T09:15:00Z',
        },
        {
          id: 'user',
          fileName: 'USER.md',
          path: `${profileDir}/memories/USER.md`,
          exists: true,
          sizeBytes: 418,
          updatedAt: '2026-12-06T09:18:00Z',
        },
        {
          id: 'memory',
          fileName: 'MEMORY.md',
          path: `${profileDir}/memories/MEMORY.md`,
          exists: true,
          sizeBytes: 1284,
          updatedAt: '2026-12-06T09:22:00Z',
        },
      ],
    };
  }

  public async getAgentProfileFiles(): Promise<AgentProfileFiles> {
    return Promise.resolve(this.buildMockAgentProfileFiles());
  }

  public async openAgentProfileFile(target: AgentProfileTarget): Promise<AgentProfileFiles> {
    const files = this.buildMockAgentProfileFiles();
    const label =
      target === 'soul'
        ? 'SOUL.md'
        : target === 'user'
          ? 'USER.md'
          : target === 'memory'
            ? 'MEMORY.md'
            : files.profileDir;
    this.toast(`Opened ${label}`, 'info');
    return Promise.resolve(files);
  }
}

export function createMockBridge(initial?: AppSnapshot): DictatorLiberatedBridge {
  return new MockDictatorLiberatedBridge(initial);
}
