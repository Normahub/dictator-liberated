import type { ThemeMode } from '@dictator-liberated/design-tokens';
import type { SupportedLocale } from '@dictator-liberated/i18n';
import type { MotionPreference } from '../theme';
import type {
  HudNoticeKind,
  HudPhase,
  HudPosition,
  HudProcessingStyle,
} from '../components/hud/types';
import type {
  OnboardingStep,
  PermissionStatus,
  PermissionTarget,
  PracticeHintKind,
  ShortcutBinding,
  ShortcutMode,
  SpeechEngineId,
} from '../components/onboarding/types';

/* ============================================================================
 * 1. Screen & Interactive State Topology (15 Screens, 90 States)
 * ============================================================================ */

export type ScreenId =
  | 'screen-tray'
  | 'screen-home'
  | 'screen-chat'
  | 'screen-dictation'
  | 'screen-onboarding'
  | 'screen-hud'
  | 'screen-model'
  | 'screen-computer'
  | 'screen-plugins'
  | 'screen-memory'
  | 'screen-messaging'
  | 'screen-host-desktop'
  | 'screen-secrets'
  | 'screen-updates'
  | 'screen-modals'
  | 'screen-flows';

export type TrayStateId =
  | 'stopped'
  | 'booting'
  | 'running'
  | 'attention'
  | 'update-ready'
  | 'error';

export type HomeStateId =
  | 'fresh'
  | 'step1-ai'
  | 'step2-pairing'
  | 'step3-ready'
  | 'error-recovery';

export type ChatStateId = 'empty' | 'active' | 'streaming' | 'vm-stopped';

export type DictationStateId =
  | 'disabled'
  | 'ready'
  | 'mode-variants'
  | 'mic-expanded'
  | 'cleanup-policy'
  | 'diagnostics-lab';

export type OnboardingStateId = OnboardingStep;

export type HudStateId = HudPhase;

export type ModelStateId =
  | 'unconfigured'
  | 'key-unsaved'
  | 'oauth-pending'
  | 'configured'
  | 'local-health'
  | 'quota-eval'
  | 'vm-internet-off'
  | 'local-custom-forms';

export type ComputerStateId =
  | 'running-stats'
  | 'local-storage'
  | 'external-migration'
  | 'snapshot-reset'
  | 'desktop-not-installed'
  | 'takeover-active'
  | 'passive-thumbnail'
  | 'activity-log';

export type PluginsStateId =
  | 'recommendations'
  | 'vm-integrations'
  | 'host-mcp'
  | 'ai-addons'
  | 'install-progress'
  | 'failure-backoff';

export type MemoryStateId =
  | 'saved-memories'
  | 'learned-knowledge'
  | 'learn-toggle-off'
  | 'empty-state'
  | 'clear-confirm';

export type MessagingStateId =
  | 'policy-matrix'
  | 'full-access'
  | 'tamper-seal'
  | 'bot-disabled-token'
  | 'bot-unpaired'
  | 'bot-pairing'
  | 'activity-log';

export type HostDesktopStateId =
  | 'os-granted'
  | 'os-missing'
  | 'remembered-answers'
  | 'optional-adapters';

export type SecretsStateId =
  | 'empty'
  | 'agent-requested'
  | 'stored-masked';

export type UpdatesStateId =
  | 'up-to-date'
  | 'update-available'
  | 'downloading-verifying'
  | 'ready-restart'
  | 'idle-auto-update'
  | 'diagnostics-about';

export type ModalsStateId =
  | 'host-confirm'
  | 'dual-channel'
  | 'searchable-picker'
  | 'setup-lab'
  | 'cli-oauth-progress'
  | 'unsaved-restart'
  | 'about-modal';

export type FlowsStateId =
  | 'flow-pairing'
  | 'flow-dictation'
  | 'flow-remote-approval'
  | 'flow-storage-migration'
  | 'flow-addon-lifecycle';

export interface ScreenStateMap {
  'screen-tray': TrayStateId;
  'screen-home': HomeStateId;
  'screen-chat': ChatStateId;
  'screen-dictation': DictationStateId;
  'screen-onboarding': OnboardingStateId;
  'screen-hud': HudStateId;
  'screen-model': ModelStateId;
  'screen-computer': ComputerStateId;
  'screen-plugins': PluginsStateId;
  'screen-memory': MemoryStateId;
  'screen-messaging': MessagingStateId;
  'screen-host-desktop': HostDesktopStateId;
  'screen-secrets': SecretsStateId;
  'screen-updates': UpdatesStateId;
  'screen-modals': ModalsStateId;
  'screen-flows': FlowsStateId;
}

export type AnyScreenStateId = ScreenStateMap[ScreenId];

export const SCREEN_STATE_INVENTORY: {
  readonly [K in ScreenId]: readonly ScreenStateMap[K][];
} = {
  'screen-tray': ['stopped', 'booting', 'running', 'attention', 'update-ready', 'error'],
  'screen-home': ['fresh', 'step1-ai', 'step2-pairing', 'step3-ready', 'error-recovery'],
  'screen-chat': ['empty', 'active', 'streaming', 'vm-stopped'],
  'screen-dictation': [
    'disabled',
    'ready',
    'mode-variants',
    'mic-expanded',
    'cleanup-policy',
    'diagnostics-lab',
  ],
  'screen-onboarding': ['step1', 'step2', 'step3', 'step4', 'step5', 'revoked-mid-use'],
  'screen-hud': ['hidden-armed', 'listening', 'transcribing', 'cleanup', 'insertion', 'error-silence'],
  'screen-model': [
    'unconfigured',
    'key-unsaved',
    'oauth-pending',
    'configured',
    'local-health',
    'quota-eval',
    'vm-internet-off',
    'local-custom-forms',
  ],
  'screen-computer': [
    'running-stats',
    'local-storage',
    'external-migration',
    'snapshot-reset',
    'desktop-not-installed',
    'takeover-active',
    'passive-thumbnail',
    'activity-log',
  ],
  'screen-plugins': [
    'recommendations',
    'vm-integrations',
    'host-mcp',
    'ai-addons',
    'install-progress',
    'failure-backoff',
  ],
  'screen-memory': [
    'saved-memories',
    'learned-knowledge',
    'learn-toggle-off',
    'empty-state',
    'clear-confirm',
  ],
  'screen-messaging': [
    'policy-matrix',
    'full-access',
    'tamper-seal',
    'bot-disabled-token',
    'bot-unpaired',
    'bot-pairing',
    'activity-log',
  ],
  'screen-host-desktop': [
    'os-granted',
    'os-missing',
    'remembered-answers',
    'optional-adapters',
  ],
  'screen-secrets': ['empty', 'agent-requested', 'stored-masked'],
  'screen-updates': [
    'up-to-date',
    'update-available',
    'downloading-verifying',
    'ready-restart',
    'idle-auto-update',
    'diagnostics-about',
  ],
  'screen-modals': [
    'host-confirm',
    'dual-channel',
    'searchable-picker',
    'setup-lab',
    'cli-oauth-progress',
    'unsaved-restart',
    'about-modal',
  ],
  'screen-flows': [
    'flow-pairing',
    'flow-dictation',
    'flow-remote-approval',
    'flow-storage-migration',
    'flow-addon-lifecycle',
  ],
} as const;

/* ============================================================================
 * 2. Core Snapshot, Incidents & Presence
 * ============================================================================ */

export type VmPhase =
  | 'NotProvisioned'
  | 'Stopped'
  | 'Provisioning'
  | 'InstallingPlugin'
  | 'Starting'
  | 'Ready'
  | 'Failed';

export type PairingSealState = 'Paired' | 'Unverified' | 'Unpaired';

export type TelegramTransportKind =
  | 'BotFatherV1'
  | 'GrammersV1'
  | 'HybridBotFatherAndGrammers'
  | 'FutureTdlibIpc';

export type TrayVisualState =
  | 'StoppedDimmed'
  | 'StartingOrbit'
  | 'RunningActive'
  | 'RecordingEqualizer'
  | 'AttentionDot'
  | 'UpdateHop'
  | 'FailedError';

export type AttentionPriorityLevel = 1 | 2 | 3 | 4;

export interface AttentionAlert {
  readonly priority: AttentionPriorityLevel;
  readonly code:
    | 'pending-secret-request'
    | 'telegram-transport-issue'
    | 'provider-signed-out'
    | 'vm-failed-or-incident';
  readonly title: string;
  readonly detail: string;
  readonly targetScreen: ScreenId;
  readonly targetState?: AnyScreenStateId;
}

export interface IncidentItem {
  readonly id: string;
  readonly title: string;
  readonly detail: string;
  readonly severity: 'info' | 'warning' | 'critical';
  readonly count: number;
  readonly firstSeenIso: string;
  readonly lastSeenIso: string;
  readonly resolved: boolean;
}

export interface PresencePrefs {
  readonly launchAtLogin: boolean;
  readonly trayModeOnly: boolean;
  readonly keepRunningInTray: boolean;
  readonly autoStartVm?: boolean;
}

export interface ProvisioningStep {
  readonly index: number;
  readonly id: string;
  readonly label: string;
  readonly status: 'pending' | 'active' | 'paused' | 'done' | 'failed';
}

export interface ProvisioningState {
  readonly active: boolean;
  readonly paused?: boolean;
  readonly pausedStage?: 'provisioning' | 'starting' | 'installing-plugin' | null;
  readonly strategy: 'golden-fast-path' | 'debian-13-fallback';
  readonly progressFraction: number;
  readonly currentStep: number;
  readonly totalSteps: number;
  readonly currentLabel: string;
  readonly etaSeconds: number | null;
  readonly steps: readonly ProvisioningStep[];
  readonly preflightHostsPassed: number;
  readonly preflightHostsTotal: number;
  readonly lastError?: string | null;
}

/* ============================================================================
 * 3. Model & Provider State
 * ============================================================================ */

export type ProviderKind =
  | 'normahub'
  | 'openrouter'
  | 'anthropic'
  | 'openai'
  | 'xai'
  | 'ollama-cloud'
  | 'local-ollama'
  | 'local-lmstudio'
  | 'local-omniroute'
  | 'custom-endpoint';

export type ReasoningEffort =
  | 'none'
  | 'minimal'
  | 'low'
  | 'medium'
  | 'high'
  | 'extra-high'
  | 'max';

export type ProtocolFamily = 'auto' | 'chat-completions' | 'responses';

export type LocalHealthStatus =
  | 'healthy'
  | 'not-running'
  | 'no-model-loaded'
  | 'model-missing'
  | 'alt-port-detected'
  | 'non-api-html';

export interface ProviderAccount {
  readonly id: string;
  readonly kind: ProviderKind;
  readonly displayName: string;
  readonly connected: boolean;
  readonly active: boolean;
  readonly authMethod: 'api-key' | 'oauth-pkce' | 'local-loopback' | 'custom-endpoint';
  readonly baseUrl?: string;
  readonly protocol?: ProtocolFamily;
  readonly maskedCredential?: string;
  readonly healthStatus?: LocalHealthStatus;
  readonly altDetectedPort?: number;
  readonly suggestedModels?: readonly string[];
  readonly lastError?: string;
}

export interface ModelDescriptor {
  readonly id: string;
  readonly displayName: string;
  readonly providerId: string;
  readonly providerLabel: string;
  readonly tier: 'flagship' | 'fast' | 'local' | 'reasoning';
  readonly supportsReasoningEffort: boolean;
  readonly contextWindow: number;
  readonly supportedEfforts?: readonly ReasoningEffort[];
  readonly defaultEffort?: ReasoningEffort | null;
}

export interface EvalSuiteSummary {
  readonly suiteName: string;
  readonly passed: number;
  readonly total: number;
  readonly medianLatencyMs: number;
  readonly timestampIso: string;
  readonly failedCases: readonly string[];
  readonly passToFailRegressions: number;
  readonly latencyRegressions: number;
  readonly httpTtfbMs: number;
  readonly wsPooledTtfbMs: number;
}

export interface ModelProbeSummary {
  readonly ok: boolean;
  readonly providerId: string;
  readonly model: string;
  readonly latencyMs: number;
  readonly message: string;
}

export interface ModelConfigState {
  readonly activeProviderId: string | null;
  readonly primaryModelId: string;
  readonly fastLaneModelId?: string | null;
  readonly autoFastLaneRouting?: boolean;
  readonly priorityProcessingSpeed?: boolean;
  readonly reasoningEffort: ReasoningEffort;
  readonly vmInternetEnabled: boolean;
  readonly autoApproveVmCommands: boolean;
  readonly backgroundReportReview: boolean;
  readonly dailyQuotaLimit: number;
  readonly dailyRequestsUsed: number;
  readonly autoCompactTokens?: number;
  readonly backgroundMemoryHourUsed: number;
  readonly backgroundMemoryHourLimit: number;
  readonly oauthPending: boolean;
  readonly oauthExpiresInSec: number | null;
  readonly oauthUrl?: string | null;
  readonly accounts: readonly ProviderAccount[];
  readonly availableModels: readonly ModelDescriptor[];
  readonly modelsFetchError?: string | null;
  readonly lastProbeResult?: ModelProbeSummary | null;
  readonly latestEval: EvalSuiteSummary | null;
}

/* ============================================================================
 * 4. Computer, VM Telemetry, Storage Migration & Desktop Takeover
 * ============================================================================ */

export interface VmProcessInfo {
  readonly pid: number;
  readonly command: string;
  readonly cpuPercent: number;
  readonly rssMb: number;
  readonly cgroup: string;
}

export interface PreResetSnapshot {
  readonly slotId: string;
  readonly label: string;
  readonly createdIso: string;
  readonly expiresInHours: number;
  readonly sizeBytes: number;
}

export interface StorageMigrationState {
  readonly active: boolean;
  readonly locationKind: 'local' | 'external';
  readonly path: string;
  readonly progressPercent: number;
  readonly usedBytes: number;
  readonly freeBytes: number;
  readonly sparseSupported: boolean;
  readonly caseSensitive: boolean;
  readonly unpluggedMissing: boolean;
  readonly autoResumeArmed: boolean;
}

export interface VmSharedFolder {
  readonly id: string;
  readonly name: string;
  readonly hostPath: string;
  readonly guestPath: string;
  readonly readOnly: boolean;
  readonly mounted: boolean;
  readonly pendingRestart: boolean;
}

export interface VmStats {
  readonly phase: VmPhase;
  readonly uptimeSeconds: number;
  readonly cpuCores: number;
  readonly maxHostCpus: number;
  readonly cpuLoadPercent: number;
  readonly loadAverage: number;
  readonly ramMb: number;
  readonly ramUsedMb: number;
  readonly maxHostRamMb: number;
  readonly diskGb: number;
  readonly diskUsedGb: number;
  readonly diskAlertHigh: boolean;
  readonly ballooningActive: boolean;
  readonly vsock8080Healthy: boolean;
  readonly vsock8642Healthy: boolean;
  readonly pendingIdleRestart: boolean;
  readonly processes: readonly VmProcessInfo[];
  readonly extraPackages: readonly string[];
  readonly consoleLines: readonly string[];
  readonly bootStageLabel?: string | null;
  readonly bootProgressPercent?: number | null;
  readonly preResetSnapshots: readonly PreResetSnapshot[];
  readonly storage: StorageMigrationState;
  readonly desktopInstalled: boolean;
  readonly desktopTakeoverActive: boolean;
  readonly desktopDetachedOpen: boolean;
  readonly desktopWsBridgeUrl?: string | null;
  readonly activityLines: readonly string[];
  readonly sharedFolders?: readonly VmSharedFolder[];
  readonly sharedFoldersPendingRestart?: boolean;
}

/* ============================================================================
 * 5. Messaging (BotFather v1, Policy Matrix v2, Tamper Seal, Phase 7 Seam)
 * ============================================================================ */

export type PolicyRuleDecision = 'allow' | 'confirm' | 'deny';

export type BotPollingState = 'Off' | 'Validating' | 'Polling' | 'Backoff' | 'Failed';

export interface ScopedAlwaysAllowRule {
  readonly id: string;
  readonly action: string;
  readonly targetLabel: string;
  readonly chatId?: string;
  readonly grantedIso: string;
}

export interface TamperSealDiff {
  readonly detected: boolean;
  readonly timestampIso: string;
  readonly reason: string;
  readonly quarantinedBackupPath: string;
  readonly diffLines: readonly string[];
}

export interface AutoResponderPermissions {
  readonly allowReply: boolean;
  readonly allowSendFiles: boolean;
  readonly allowCreateNotes: boolean;
  readonly allowReadThisChat: boolean;
  readonly allowWebSearch: boolean;
  readonly allowCodeExecution: boolean;
  readonly allowBrowser: boolean;
  readonly allowMediaTools: boolean;
  readonly allowHostNotifications: boolean;
  readonly allowReadCalendar: boolean;
  readonly allowMemoryRead: boolean;
}

export interface AutoResponderContactRule {
  readonly userId: number;
  readonly displayName: string;
  readonly username?: string | null;
  readonly avatarDataUrl?: string | null;
  readonly enabled: boolean;
  readonly permissions: AutoResponderPermissions;
  readonly customInstructions?: string | null;
}

export interface TelegramAutoResponderPolicy {
  readonly enabled: boolean;
  readonly contacts: readonly AutoResponderContactRule[];
}

export interface TelegramContactItem {
  readonly userId: number;
  readonly displayName: string;
  readonly username?: string | null;
  readonly phoneMasked?: string | null;
  readonly avatarDataUrl?: string | null;
}

export interface TelegramPermissionsPolicy {
  readonly schemaVersion: 2;
  readonly agentInMessagingEnabled: boolean;
  readonly fullAccessEnabled: boolean;
  readonly maxMessagesPerRead: number;
  readonly readSearchRule: PolicyRuleDecision;
  readonly sendMessageFileRule: PolicyRuleDecision;
  readonly savedMessagesRule: PolicyRuleDecision;
  readonly blockedChatIds: readonly string[];
  readonly alwaysAllowedRules: readonly ScopedAlwaysAllowRule[];
  readonly autoResponder?: TelegramAutoResponderPolicy;
  readonly tamperDiff: TamperSealDiff | null;
}

export interface BotFatherStatus {
  readonly transportKind: TelegramTransportKind;
  readonly v2TdlibSlotReason: string;
  readonly enabled: boolean;
  readonly tokenConfigured: boolean;
  readonly maskedTokenPreview: string | null;
  readonly pollingState: BotPollingState;
  readonly pairingSeal: PairingSealState;
  readonly pairingFingerprint: string | null;
  readonly pairingCode: string | null;
  readonly pairingCodeExpiresInSec: number | null;
  readonly pairingFailuresTotal: number;
  readonly pairingBurned: boolean;
  readonly pairedOwnerHandle: string | null;
  readonly pairedOwnerChatId: number | null;
  readonly conflict409Count3h: number;
  readonly lastConflictIso: string | null;
  readonly webhookAutoReclaimed: boolean;
  readonly botUsername: string | null;
  readonly botAvatarDataUrl?: string | null;
  readonly canReadAllGroupMessages?: boolean | null;
  readonly lastError: string | null;
}

export type MtprotoAuthStep =
  | 'disconnected'
  | 'qr-ready'
  | 'awaiting-phone'
  | 'awaiting-code'
  | 'awaiting-2fa'
  | 'connected'
  | 'flood-wait'
  | 'error';

export interface MtprotoAccountStatus {
  readonly supportedInCurrentPhase: boolean;
  readonly authStep: MtprotoAuthStep;
  readonly accountLabel: string | null;
  readonly displayName?: string | null;
  readonly avatarDataUrl?: string | null;
  readonly qrLoginUrl: string | null;
  readonly qrExpiresInSec: number | null;
  readonly apiCredentialsConfigured: boolean;
  readonly apiCredentialsSource: 'build-env' | 'custom-override' | 'missing';
  readonly customApiIdOverride: string | null;
  readonly hasCustomApiHashOverride: boolean;
  readonly maskedPhoneHint: string | null;
  readonly twoFactorHint: string | null;
  readonly floodWaitSecondsRemaining: number | null;
  readonly lastError: string | null;
  readonly sessionVaultStorage: 'host-secret-vault' | 'none';
  readonly hybridModeActive: boolean;
  readonly fastPathUnlocked: boolean;
  readonly personalWatchUnlocked: boolean;
  readonly aiToolsEnabled?: boolean;
}

export interface TelegramActivityEntry {
  readonly id: string;
  readonly timestampIso: string;
  readonly calendarDay: string;
  readonly action: string;
  readonly target: string;
  readonly origin: 'owner' | 'agent' | 'sub-agent' | 'automation';
  readonly outcome: 'allowed' | 'approved' | 'declined' | 'blocked';
  readonly detail: string;
}

/* ============================================================================
 * 6. Host Desktop Permissions, Scripts, Adapters & Secrets Vault
 * ============================================================================ */

export interface HostScriptPolicyItem {
  readonly id: 'show_notification' | 'set_volume' | 'create_note' | 'todays_events' | 'open_https_link';
  readonly label: string;
  readonly constraint: string;
  readonly decision: PolicyRuleDecision;
}

export interface RememberedAnswerItem {
  readonly id: string;
  readonly decision: 'always-allow' | 'never-allow';
  readonly actionTitle: string;
  readonly scopeLabel: string;
  readonly targetLabel?: string;
  readonly savedIso: string;
}

export interface OptionalAdapterStatus {
  readonly id: 'contacts-calendars' | 'os-notes-reminders' | 'ide-workspace-bridge';
  readonly label: string;
  readonly description: string;
  readonly requiredInCore: boolean;
  readonly availableOnPlatform: boolean;
  readonly connected: boolean;
}

export interface HostDesktopState {
  readonly accessibilityGranted: boolean;
  readonly scriptsMasterEnabled: boolean;
  readonly vaultSaveError: string | null;
  readonly scripts: readonly HostScriptPolicyItem[];
  readonly rememberedAnswers: readonly RememberedAnswerItem[];
  readonly adapters: readonly OptionalAdapterStatus[];
}

export interface PendingSecretRequest {
  readonly id: string;
  readonly secretName: string;
  readonly reason: string;
  readonly requestedSecondsAgo: number;
  readonly timeoutSeconds: number;
}

export interface StoredSecretSlot {
  readonly name: string;
  readonly maskedPreview: string;
  readonly exportToVm: boolean;
  readonly updatedIso: string;
}

export interface SecretsVaultState {
  readonly vaultUnlocked: boolean;
  readonly pendingRequests: readonly PendingSecretRequest[];
  readonly storedSecrets: readonly StoredSecretSlot[];
}

/* ============================================================================
 * 7. Plugins, Host MCP & Add-Ons
 * ============================================================================ */

export type PluginCategoryTab = 'for-you' | 'apps' | 'services' | 'vm-add-ons';

export interface CapabilityProfile {
  readonly id: string;
  readonly label: string;
  readonly detectedOnHost: boolean;
}

export interface VmServicePlugin {
  readonly id: string;
  readonly name: string;
  readonly category: 'everyday' | 'productivity' | 'social' | 'build-deploy' | 'skill';
  readonly description: string;
  readonly installed: boolean;
  readonly connected: boolean;
  readonly authKind: 'oauth' | 'cli-device' | 'api-key' | 'none';
}

export interface HostMcpToolRule {
  readonly id: string;
  readonly label: string;
  readonly kind: 'read' | 'interact';
  readonly decision: PolicyRuleDecision;
}

export interface HostMcpServer {
  readonly id: string;
  readonly name: string;
  readonly preset: boolean;
  readonly optionalAdapter: boolean;
  readonly availableOnPlatform: boolean;
  readonly connected: boolean;
  readonly transport: 'stdio' | 'streamable-http';
  readonly advertisedToolsCount: number;
  readonly lastError: string | null;
  readonly rules: readonly HostMcpToolRule[];
  readonly url?: string;
  readonly command?: string;
  readonly hasAuthToken?: boolean;
  readonly envKeys?: readonly string[];
  readonly headerKeys?: readonly string[];
}

export interface McpServerFormInput {
  readonly id: string;
  readonly transport?: 'stdio' | 'streamable-http';
  readonly url?: string;
  readonly command?: string;
  readonly args?: readonly string[];
  readonly authToken?: string;
  readonly headers?: Readonly<Record<string, string>>;
  readonly env?: Readonly<Record<string, string>>;
  readonly declaredSecrets?: readonly string[];
}

export interface McpServerTestResult {
  readonly ok: boolean;
  readonly transport: 'stdio' | 'streamable-http';
  readonly statusMessage: string;
  readonly toolsCount: number;
  readonly toolNames: readonly string[];
}

export interface VmAddonInstallProgress {
  readonly addonId: string;
  readonly addonName: string;
  readonly sizeLabel: string;
  readonly stageIndex: number;
  readonly stageTotal: 14;
  readonly stageName: string;
  readonly progressPercent: number;
  readonly elapsedSeconds: number;
  readonly logLines: readonly string[];
}

export interface VmAddonItem {
  readonly id: string;
  readonly name: string;
  readonly sizeLabel: string;
  readonly installed: boolean;
  readonly required?: boolean;
  readonly failureAttempts: number;
  readonly backoffNote: string | null;
  readonly outdatedBaseImage: boolean;
}

export interface ClaudeCodeCliState {
  readonly installed: boolean;
  readonly signedIn: boolean;
  readonly version: string | null;
  readonly enabled: boolean;
  readonly perTaskConfirmation: boolean;
  readonly allowShellCommands: boolean;
  readonly modelOverride: 'default' | 'sonnet' | 'opus';
  readonly allowedFolders: readonly string[];
  readonly activeJobLabel: string | null;
  readonly activeJobStep: string | null;
}

export interface PluginsState {
  readonly profiles: readonly CapabilityProfile[];
  readonly vmServices: readonly VmServicePlugin[];
  readonly hostMcpServers: readonly HostMcpServer[];
  readonly vmAddons: readonly VmAddonItem[];
  readonly activeInstall: VmAddonInstallProgress | null;
  readonly claudeCode: ClaudeCodeCliState;
  readonly v2DesignLaneNote: string;
  readonly phoneCallerId: string;
  readonly phonePreCallConfirm: boolean;
  readonly phoneDailyLimit: number;
  readonly phoneConcurrentLimit: number;
}

/* ============================================================================
 * 8. Memory & Learned Knowledge
 * ============================================================================ */

export type MemoryKind = 'Profile' | 'Preference' | 'Person' | 'Project' | 'Routine' | 'Fact';

export interface SavedMemoryItem {
  readonly id: string;
  readonly kind: MemoryKind;
  readonly content: string;
  readonly source: string;
  readonly ageLabel: string;
  readonly uses: number;
}

export interface ToolLessonItem {
  readonly id: string;
  readonly kind: 'fix' | 'pitfall' | 'recipe';
  readonly title: string;
  readonly detail: string;
  readonly helpfulCount: number;
  readonly harmfulCount: number;
  readonly status: 'active' | 'ready' | 'retired';
}

export interface MemoryState {
  readonly deepMemoryInstalled: boolean;
  readonly deepMemoryEnabled: boolean;
  readonly deepMemoryFactsCount: number;
  readonly deepMemoryObservationsCount: number;
  readonly deepMemoryPendingSync: number;
  readonly deepMemoryLastSyncLabel: string;
  readonly learnFromMessagingUsage: boolean;
  readonly usageEvents30dCount: number;
  readonly lastDailyReflectionLabel: string;
  readonly lastReflectionIso?: string | null;
  readonly clearGeneration: number;
  readonly savedMemories: readonly SavedMemoryItem[];
  readonly lessonsAndRecipes: readonly ToolLessonItem[];
  readonly lastRecallQuery: string;
  readonly lastRecallAnswer: string | null;
}

/* ============================================================================
 * 9. Dictation, Updates, Diagnostics, Confirmations & Setup Lab
 * ============================================================================ */

export type VoiceShortcutTarget = 'chat' | 'insert';

export type SoundCueId =
  | 'start'
  | 'stop'
  | 'done'
  | 'cancel'
  | 'error'
  | 'agent_reply'
  | 'approval_request'
  | 'agent_error';

export type HudSnapPosition =
  | 'top-left'
  | 'top-center'
  | 'top-right'
  | 'center-left'
  | 'center'
  | 'center-right'
  | 'bottom-left'
  | 'bottom-center'
  | 'bottom-right';

export interface DictationRuntimeState {
  readonly enabled: boolean;
  readonly onboardingComplete: boolean;
  readonly onboardingStep: OnboardingStep;
  readonly microphoneStatus: PermissionStatus;
  readonly accessibilityStatus: PermissionStatus;
  readonly speechPermissionStatus: PermissionStatus;
  readonly shortcut: ShortcutBinding;
  readonly shortcutMode: ShortcutMode;
  readonly cancelKey: string;
  readonly tapOrHoldEnabled: boolean;
  readonly speechEngine: SpeechEngineId;
  readonly languagePreference: string;
  readonly whisperModel?: 'base' | 'small' | 'medium';
  readonly downloadedWhisperModels?: readonly string[];
  readonly activeWhisperModel?: string | null;
  readonly whisperLanguagePacks?: readonly string[];
  readonly whisperInstalled: boolean;
  readonly aiCleanupEnabled: boolean;
  readonly avoidBluetoothMic: boolean;
  readonly micWarmMode: 'cold' | 'warm';
  readonly inputDeviceId: string;
  readonly soundEffectsEnabled: boolean;
  readonly soundVolume: number;
  readonly muteOtherAudio: boolean;
  readonly voiceShortcutTarget?: VoiceShortcutTarget;
  readonly hudPosition: HudPosition;
  readonly hudSnapPosition?: HudSnapPosition;
  readonly hudPlacement: 'below-bar' | 'inside-bar' | 'bottom' | 'hidden';
  readonly processingStyle: HudProcessingStyle;
  readonly liveTypingEnabled: boolean;
  readonly restoreClipboard: boolean;
  readonly copyOnlyMode: boolean;
  readonly tapWatchdogInterrupted: boolean;
  readonly hudPreviewPhase: HudPhase;
  readonly hudPreviewRms: number;
  readonly hudPreviewCommitted: string;
  readonly hudPreviewVolatile: string;
  readonly hudPreviewNoticeKind: HudNoticeKind | null;
  readonly practiceHint: PracticeHintKind;
  readonly practiceTranscript: string;
}

export interface AudioInputDeviceInfo {
  readonly uid: string;
  readonly name: string;
  readonly transport: string;
  readonly isDefault: boolean;
}

export interface LiveDictationResult {
  readonly ok: boolean;
  readonly transcript: string | null;
  readonly durationMs: number;
  readonly peakDbfs?: number | null;
  readonly source: string;
  readonly statusMessage: string;
}

export type OverlayTransparencyMode = 'auto' | 'transparent' | 'solid';
export type GraphicsAccelerationMode = 'auto' | 'hardware' | 'compatibility';

export interface DesktopSettings {
  readonly hudOverlayEnabled: boolean;
  readonly confirmOverlayEnabled: boolean;
  readonly replyToastEnabled: boolean;
  readonly trayPopoverEnabled: boolean;
  readonly overlayTransparency: OverlayTransparencyMode;
  readonly overlaysAlwaysOnTop: boolean;
  readonly graphicsAcceleration: GraphicsAccelerationMode;
  readonly minimizeToTray: boolean;
  readonly launchAtLogin: boolean;
}

export interface ReplyToastPayload {
  readonly conversationId: string;
  readonly title: string;
  readonly preview: string;
  readonly model?: string | null;
  readonly timestampMs: number;
}

export interface DictationShortcutStatus {
  readonly backend: 'system' | 'portal' | 'in_app';
  readonly active: boolean;
  readonly manualSnippet?: string;
  readonly detail: string;
}

export interface MicLevelSample {
  readonly level: number;
  readonly peak: number;
  readonly dbfs: number;
  readonly speaking: boolean;
  readonly device: string;
}

export interface UpdatesDiagnosticsState {
  readonly appVersion: string;
  readonly appBuild: number;
  readonly gitCommit: string;
  readonly buildDate: string;
  readonly hostOsLabel: string;
  readonly agentVersion: string;
  readonly agentChannel: 'stable' | 'beta';
  readonly agentUpdateAvailable: string | null;
  readonly appUpdateAvailable: string | null;
  readonly appUpdateBuild: number | null;
  readonly downloadProgressPercent: number | null;
  readonly verifyingSignatures: boolean;
  readonly stagedReadyToRestart: boolean;
  readonly nightlyAutoAgentUpdate: boolean;
  readonly autoInstallAppUpdates: boolean;
  readonly lastCheckedLabel: string;
  readonly lastRollbackBlamedTag: string | null;
  readonly releaseNotes?: string | null;
  readonly releaseUrl?: string | null;
  readonly installStrategy?:
    | 'windows-exe'
    | 'windows-msi'
    | 'linux-deb'
    | 'linux-rpm'
    | 'manual-release-page'
    | null;
  readonly assetName?: string | null;
  readonly updateError?: string | null;
}

export interface TelegramActionPreview {
  readonly actionLabel: string;
  readonly chatId: number;
  readonly recipientName: string;
  readonly recipientUsername?: string | null;
  readonly recipientAvatarDataUrl?: string | null;
  readonly messageText?: string | null;
}

export interface RuntimeConfirmRequest {
  readonly id: string;
  readonly title: string;
  readonly toolLabel: string;
  readonly callerOrigin: string;
  readonly detailBody: string;
  readonly allowRememberCheckbox: boolean;
  readonly dualChannelActive: boolean;
  readonly botWinnerState: 'active' | 'desktop-won' | 'bot-won';
  readonly winnerOutcome: 'pending' | 'approved' | 'declined';
  readonly botTokenHex: string;
  readonly telegramPreview?: TelegramActionPreview | null;
}

export interface CliOAuthSession {
  readonly active: boolean;
  readonly providerLabel: string;
  readonly oneTimeCode: string;
  readonly verificationUrl: string;
  readonly pollElapsedSec: number;
}

export interface SetupDoctorCategory {
  readonly index: number;
  readonly title: string;
  readonly status: 'done' | 'in-progress' | 'needs-human' | 'na-v1' | 'tracked';
  readonly detail: string;
}

export type SetupLabScenarioId =
  | 'fresh-unpaired'
  | 'pairing-waiting'
  | 'model-signed-out'
  | 'provisioning-golden'
  | 'ready-healthy'
  | 'tamper-detected'
  | 'vm-boot-failed';

export interface ToastMessage {
  readonly id: string;
  readonly text: string;
  readonly tone: 'info' | 'success' | 'warning' | 'error';
  readonly actionLabel?: string;
  readonly onAction?: () => void;
}

/* ============================================================================
 * 10. Unified AppSnapshot
 * ============================================================================ */

export interface OobeStatusState {
  readonly showOnLaunch: boolean;
  readonly completed: boolean;
  readonly skipped: boolean;
}

export interface AppSnapshot {
  readonly locale: SupportedLocale;
  readonly themeMode: ThemeMode;
  readonly motionPreference: MotionPreference;
  readonly reducedMotion: boolean;
  readonly activeScreen: ScreenId;
  readonly activeStates: { readonly [K in ScreenId]: ScreenStateMap[K] };
  readonly oobe: OobeStatusState;
  readonly trayVisualState: TrayVisualState;
  readonly attentionAlert: AttentionAlert | null;
  readonly presence: PresencePrefs;
  readonly vm: VmStats;
  readonly provisioning: ProvisioningState;
  readonly models: ModelConfigState;
  readonly botFather: BotFatherStatus;
  readonly mtproto: MtprotoAccountStatus;
  readonly telegramPolicy: TelegramPermissionsPolicy;
  readonly telegramActivity: readonly TelegramActivityEntry[];
  readonly hostDesktop: HostDesktopState;
  readonly secrets: SecretsVaultState;
  readonly plugins: PluginsState;
  readonly memory: MemoryState;
  readonly dictation: DictationRuntimeState;
  readonly updates: UpdatesDiagnosticsState;
  readonly incidents: readonly IncidentItem[];
  readonly activeConfirmation: RuntimeConfirmRequest;
  readonly pendingConfirmations?: readonly RuntimeConfirmRequest[];
  readonly cliOAuth: CliOAuthSession;
  readonly setupDoctor: readonly SetupDoctorCategory[];
  readonly setupLabSpeed: 1 | 5 | 20;
  readonly setupLabScenario: SetupLabScenarioId;
  readonly unsavedApiKeyDraft: string;
  readonly lastDiagnosticsExportPath: string | null;
  readonly desktopSettings?: DesktopSettings;
}

/* ============================================================================
 * 11. Typed Tauri IPC Events & Bridge Action Contract
 * ============================================================================ */

export type HermesConversationChannel = 'desktop' | 'telegram';

export type HermesToolSource = 'dictator_liberated_mcp' | 'standard';

export type HermesToolInvocationStatus =
  | 'running'
  | 'awaiting_approval'
  | 'completed'
  | 'error';

export interface HermesToolInvocation {
  readonly id: string;
  readonly toolName: string;
  readonly displayName: string;
  readonly source: HermesToolSource;
  readonly mcpServer?: string | null;
  readonly status: HermesToolInvocationStatus;
  readonly startedAtMs: number;
  readonly finishedAtMs?: number | null;
  readonly summary?: string | null;
  readonly isError?: boolean;
}

export interface HermesChatAttachmentInput {
  readonly id: string;
  readonly name: string;
  readonly mimeType: string;
  readonly sizeBytes: number;
  readonly kind: 'image' | 'file';
  readonly base64Data?: string;
  readonly textContent?: string;
  readonly previewDataUrl?: string;
}

export interface HermesChatAttachmentSummary {
  readonly id: string;
  readonly name: string;
  readonly mimeType: string;
  readonly sizeBytes: number;
  readonly kind: 'image' | 'file';
  readonly previewDataUrl?: string | null;
}

export interface HermesContextUsage {
  readonly usedTokens: number;
  readonly promptTokens: number;
  readonly completionTokens: number;
  readonly contextWindow: number;
  readonly remainingTokens: number;
  readonly estimated: boolean;
}

export interface SlashCommandDescriptor {
  readonly command: string;
  readonly description: string;
  readonly usageHint?: string | null;
  readonly category: 'harness' | 'hermes' | 'plugin';
  readonly fromPlugin: boolean;
  readonly localOnly: boolean;
}

export interface SlashCommandExecutionResult {
  readonly handled: boolean;
  readonly localOnly: boolean;
  readonly action?:
    | 'new_chat'
    | 'clear_chat'
    | 'model_updated'
    | 'title_updated'
    | 'reply'
    | 'forward_to_agent'
    | null;
  readonly replyText?: string | null;
  readonly conversation?: HermesConversationDetail | null;
  readonly error?: string | null;
}

export interface VmTtyExecResult {
  readonly stdout: string;
  readonly stderr: string;
  readonly exitCode: number;
  readonly cwd: string;
  readonly user: string;
}

export type AgentProfileTarget = 'soul' | 'user' | 'memory' | 'folder';

export interface AgentProfileFileInfo {
  readonly id: 'soul' | 'user' | 'memory';
  readonly fileName: string;
  readonly path: string;
  readonly exists: boolean;
  readonly sizeBytes: number;
  readonly updatedAt: string | null;
}

export interface AgentProfileFiles {
  readonly profileDir: string;
  readonly files: readonly AgentProfileFileInfo[];
}

export interface HermesChatMessage {
  readonly id: string;
  readonly role: 'user' | 'assistant' | 'system';
  readonly content: string;
  readonly createdAtMs: number;
  readonly model?: string | null;
  readonly status?: 'complete' | 'streaming' | 'cancelled' | 'error';
  readonly error?: string | null;
  readonly attachments?: readonly HermesChatAttachmentSummary[];
  readonly toolInvocations?: readonly HermesToolInvocation[];
  readonly reasoning?: string | null;
  readonly thinkingDurationMs?: number | null;
  readonly senderName?: string | null;
  readonly senderUsername?: string | null;
  readonly senderAvatarDataUrl?: string | null;
  readonly senderIsExternal?: boolean;
}

export interface HermesConversationSummary {
  readonly id: string;
  readonly title: string;
  readonly channel: HermesConversationChannel;
  readonly updatedAtMs: number;
  readonly createdAtMs: number;
  readonly messageCount: number;
  readonly lastMessagePreview: string;
  readonly model?: string | null;
  readonly providerId?: string | null;
  readonly titleAutoGenerated?: boolean;
  readonly contextUsage?: HermesContextUsage | null;
  readonly workingDir?: string | null;
  readonly peerChatId?: number | null;
  readonly peerDisplayName?: string | null;
  readonly peerUsername?: string | null;
  readonly peerAvatarDataUrl?: string | null;
  readonly botUsername?: string | null;
  readonly botAvatarDataUrl?: string | null;
  readonly peerIsGroup?: boolean;
}

export interface HermesConversationDetail {
  readonly summary: HermesConversationSummary;
  readonly messages: readonly HermesChatMessage[];
  readonly queued?: boolean;
}

export interface HermesQueuedMessage {
  readonly id: string;
  readonly conversationId: string;
  readonly prompt: string;
  readonly attachmentCount: number;
  readonly source: 'voice' | 'chat';
  readonly createdAtMs: number;
}

export interface HermesChatQueueUpdatedEvent {
  readonly conversationId: string;
  readonly items: readonly HermesQueuedMessage[];
}

export interface HermesChatStreamEvent {
  readonly conversationId: string;
  readonly messageId: string;
  readonly delta: string;
  readonly reasoningDelta?: string | null;
  readonly done: boolean;
  readonly error?: string | null;
  readonly cancelled?: boolean;
  readonly toolInvocation?: HermesToolInvocation | null;
  readonly contextUsage?: HermesContextUsage | null;
  readonly title?: string | null;
}

export type BridgeEventMap = {
  'app://snapshot-updated': AppSnapshot;
  'vm://provisioning-progress': ProvisioningState;
  'vm://boot-progress': { readonly label: string; readonly percent: number };
  'vm://stats-updated': VmStats;
  'vm://console-line': { readonly line: string };
  'vm://migration-progress': StorageMigrationState;
  'dictation://hud-state': {
    readonly phase: HudPhase;
    readonly rmsLevel: number;
    readonly peakLevel: number;
    readonly committedText: string;
    readonly volatileText: string;
    readonly rtl: boolean;
    readonly noticeKind: HudNoticeKind | null;
    readonly transientNotice?: string | null;
    readonly animStyle: HudProcessingStyle;
  };
  'confirm://prompt-opened': RuntimeConfirmRequest;
  'confirm://prompt-resolved': {
    readonly id: string;
    readonly winner: 'desktop' | 'bot';
    readonly outcome: 'approved' | 'declined';
  };
  'telegram://mtproto-auth-state': MtprotoAccountStatus;
  'telegram://mtproto-qr-updated': { readonly qrLoginUrl: string };
  'plugin://install-progress': VmAddonInstallProgress;
  'log://activity-appended': { readonly line: string };
  'system://appearance-changed': {
    readonly themeMode?: ThemeMode;
    readonly reducedMotion?: boolean;
    readonly locale?: SupportedLocale;
  };
  'ui://toast': ToastMessage;
  'dictator-liberated://mic-level': MicLevelSample;
  'dictator-liberated://hud-visibility': {
    readonly visible: boolean;
    readonly position: HudSnapPosition;
  };
  'dictator-liberated://chat-stream': HermesChatStreamEvent;
  'dictator-liberated://chat-conversations-updated': {
    readonly conversationId: string;
    readonly channel?: string;
  };
  'dictator-liberated://voice-dispatched': {
    readonly conversationId: string;
    readonly title: string;
    readonly queuedPosition?: number | null;
    readonly preview?: string;
  };
  'dictator-liberated://live-transcript': {
    readonly committedText: string;
    readonly volatileText: string;
    readonly phase: 'listening' | 'transcribing' | 'done' | 'error';
  };
  'dictator-liberated://chat-insert-draft': {
    readonly text: string;
    readonly focus: boolean;
  };
};

export type BridgeEventName = keyof BridgeEventMap;

export interface DictatorLiberatedBridge {
  readonly mode: 'tauri' | 'browser-preview';
  getSnapshot: () => Promise<AppSnapshot>;
  subscribe: <K extends BridgeEventName>(
    event: K,
    handler: (payload: BridgeEventMap[K]) => void,
  ) => () => void;

  navigate: <K extends ScreenId>(screen: K, state?: ScreenStateMap[K]) => Promise<AppSnapshot>;
  setScreenState: <K extends ScreenId>(screen: K, state: ScreenStateMap[K]) => Promise<AppSnapshot>;
  setLocale: (locale: SupportedLocale) => Promise<AppSnapshot>;
  setThemeMode: (mode: ThemeMode) => Promise<AppSnapshot>;
  setMotionPreference: (pref: MotionPreference) => Promise<AppSnapshot>;
  setPresencePrefs: (prefs: Partial<PresencePrefs>) => Promise<AppSnapshot>;
  setDesktopSettings?: (patch: Partial<DesktopSettings>) => Promise<AppSnapshot>;
  quitApp?: () => Promise<void>;
  openExternalUrl: (url: string) => Promise<void>;
  revealInFileManager: (path: string) => Promise<void>;

  startProvisioning: () => Promise<AppSnapshot>;
  pauseWorkspaceSetup?: () => Promise<AppSnapshot>;
  resumeWorkspaceSetup?: () => Promise<AppSnapshot>;
  startVm: () => Promise<AppSnapshot>;
  stopVm: () => Promise<AppSnapshot>;
  restartVm: () => Promise<AppSnapshot>;
  resetVmDisk: () => Promise<AppSnapshot>;
  removeVm: () => Promise<AppSnapshot>;
  setVmResources: (patch: { cpuCores?: number; ramMb?: number; addDiskGb?: number }) => Promise<AppSnapshot>;
  pickVmSharedFolder?: () => Promise<string | null>;
  addVmSharedFolder?: (input: { hostPath: string; name?: string; readOnly?: boolean }) => Promise<AppSnapshot>;
  updateVmSharedFolder?: (id: string, readOnly: boolean) => Promise<AppSnapshot>;
  removeVmSharedFolder?: (id: string) => Promise<AppSnapshot>;
  execVmConsole: (command: string) => Promise<AppSnapshot>;
  vmTtyExec?: (command: string, cwd?: string) => Promise<VmTtyExecResult>;
  vmTtyReset?: () => Promise<VmTtyExecResult>;
  killVmProcess: (pid: number) => Promise<AppSnapshot>;
  installVmPackages: (source: 'apt' | 'pip', names: string) => Promise<AppSnapshot>;
  restorePreResetCopy: (slotId: string) => Promise<AppSnapshot>;
  deletePreResetCopy: (slotId: string) => Promise<AppSnapshot>;
  migrateVmStorage: (targetPath: string) => Promise<AppSnapshot>;
  revertLocalStorage: () => Promise<AppSnapshot>;
  setDesktopTakeover: (active: boolean) => Promise<AppSnapshot>;
  openDetachedDesktop: () => Promise<AppSnapshot>;
  closeDetachedDesktop: () => Promise<AppSnapshot>;
  readonly attachDesktopViewport?: () => Promise<AppSnapshot>;

  setUnsavedApiKeyDraft: (draft: string) => Promise<AppSnapshot>;
  clearUnsavedApiKeyDraft: () => Promise<AppSnapshot>;
  connectApiKeyProvider: (kind: ProviderKind, apiKey: string) => Promise<AppSnapshot>;
  connectLocalProvider: (
    kind: 'local-ollama' | 'local-lmstudio' | 'local-omniroute',
    url: string,
  ) => Promise<AppSnapshot>;
  connectCustomEndpoint: (params: {
    id?: string;
    displayName: string;
    baseUrl: string;
    protocol: ProtocolFamily;
    modelId: string;
    apiKey: string;
  }) => Promise<AppSnapshot>;
  activateProvider: (providerId: string) => Promise<AppSnapshot>;
  removeProvider: (providerId: string) => Promise<AppSnapshot>;
  fetchProviderModels: (
    providerId?: string,
    baseUrl?: string,
    apiKey?: string,
  ) => Promise<AppSnapshot>;
  startNormahubOAuth: () => Promise<AppSnapshot>;
  cancelOAuth: () => Promise<AppSnapshot>;
  setModelConfig: (patch: Partial<ModelConfigState>) => Promise<AppSnapshot>;
  runModelProbe: (modelId?: string, prompt?: string) => Promise<AppSnapshot>;
  runEvalSuite: (suite?: string) => Promise<AppSnapshot>;
  getAgentProfileFiles?: () => Promise<AgentProfileFiles>;
  openAgentProfileFile?: (target: AgentProfileTarget) => Promise<AgentProfileFiles>;

  completeOobe: () => Promise<AppSnapshot>;
  skipOobe: () => Promise<AppSnapshot>;
  reopenOobe: () => Promise<AppSnapshot>;

  saveBotToken: (token: string) => Promise<AppSnapshot>;
  removeBotToken: () => Promise<AppSnapshot>;
  setBotEnabled: (enabled: boolean) => Promise<AppSnapshot>;
  startBotPairing: () => Promise<AppSnapshot>;
  completeBotPairingSimulated: (ownerHandle?: string) => Promise<AppSnapshot>;
  cancelBotPairing: () => Promise<AppSnapshot>;
  disconnectBot: () => Promise<AppSnapshot>;
  updateTelegramPermissions: (patch: Partial<TelegramPermissionsPolicy>) => Promise<AppSnapshot>;
  blockTelegramChat: (chatIdOrHandle: string) => Promise<AppSnapshot>;
  unblockTelegramChat?: (chatIdOrHandle: string) => Promise<AppSnapshot>;
  forgetAlwaysAllowRule: (ruleId: string) => Promise<AppSnapshot>;
  restoreTamperedPolicy: (action: 'restore-baseline' | 'keep-reset') => Promise<AppSnapshot>;
  clearTelegramActivityLog: () => Promise<AppSnapshot>;
  exportTelegramActivityLog: () => Promise<string>;
  getMtprotoAccountStatus: () => Promise<AppSnapshot>;
  startMtprotoQrLogin: () => Promise<AppSnapshot>;
  pollMtprotoQrLogin: (simulateComplete?: boolean) => Promise<AppSnapshot>;
  startMtprotoPhoneLogin: (phoneNumber: string) => Promise<AppSnapshot>;
  submitMtprotoCode: (code: string) => Promise<AppSnapshot>;
  mtprotoResendCode?: () => Promise<AppSnapshot>;
  submitMtproto2fa: (password: string) => Promise<AppSnapshot>;
  logoutMtproto: () => Promise<AppSnapshot>;
  logoutMtprotoAccount: () => Promise<AppSnapshot>;
  setMtprotoAiToolsEnabled?: (enabled: boolean) => Promise<AppSnapshot>;
  listMtprotoContacts?: (forceRefresh?: boolean) => Promise<readonly TelegramContactItem[]>;
  hydrateMtprotoContactAvatars?: (
    userIds: readonly number[],
  ) => Promise<Record<number, string>>;
  setMtprotoApiOverride: (
    override: { readonly apiId: string; readonly apiHash: string } | null,
  ) => Promise<AppSnapshot>;

  resolveConfirmation: (
    channel: 'desktop' | 'bot',
    outcome: 'approved' | 'declined',
    remember?: boolean,
    tokenHex?: string,
  ) => Promise<AppSnapshot>;
  getActiveConfirmationPrompt?: () => Promise<RuntimeConfirmRequest | null>;
  getActiveReplyToast?: () => Promise<ReplyToastPayload | null>;
  dismissReplyToast?: () => Promise<void>;
  openChatFromReplyToast?: (conversationId: string) => Promise<void>;
  resetConfirmationRace: () => Promise<AppSnapshot>;
  updateHostScriptRule: (
    scriptId: HostScriptPolicyItem['id'],
    decision: PolicyRuleDecision,
  ) => Promise<AppSnapshot>;
  setHostDesktopPrefs: (patch: {
    scriptsMasterEnabled?: boolean;
  }) => Promise<AppSnapshot>;
  forgetRememberedAnswer: (id: string) => Promise<AppSnapshot>;
  saveSecret: (name: string, value: string, exportToVm: boolean) => Promise<AppSnapshot>;
  deleteSecret: (name: string) => Promise<AppSnapshot>;
  respondSecretRequest: (
    requestId: string,
    value: string | null,
    opts?: { name?: string; exportToVm?: boolean },
  ) => Promise<AppSnapshot>;
  approvePendingSecret?: (
    requestId: string,
    value: string,
    opts?: { name?: string; exportToVm?: boolean },
  ) => Promise<AppSnapshot>;
  declinePendingSecret?: (requestId: string) => Promise<AppSnapshot>;

  installPlugin: (addonId: string) => Promise<AppSnapshot>;
  removePlugin: (addonId: string) => Promise<AppSnapshot>;
  cancelPluginInstall: () => Promise<AppSnapshot>;
  retryFailedPlugin: (addonId: string) => Promise<AppSnapshot>;
  connectVmService: (serviceId: string) => Promise<AppSnapshot>;
  disconnectVmService?: (serviceId: string) => Promise<AppSnapshot>;
  importMcpServer: (spec: string | McpServerFormInput) => Promise<AppSnapshot>;
  testMcpServer?: (spec: string | McpServerFormInput) => Promise<McpServerTestResult>;
  removeMcpServer: (id: string) => Promise<AppSnapshot>;
  connectHostMcpPreset: (serverId: string) => Promise<AppSnapshot>;
  disconnectHostMcpPreset?: (serverId: string) => Promise<AppSnapshot>;
  updateMcpToolRule: (
    serverId: string,
    ruleId: string,
    decision: PolicyRuleDecision,
  ) => Promise<AppSnapshot>;
  addMemory: (kind: MemoryKind, content: string) => Promise<AppSnapshot>;
  forgetMemory: (memoryId: string) => Promise<AppSnapshot>;
  queryDeepMemory: (query: string) => Promise<AppSnapshot>;
  setMemoryPrefs: (patch: {
    deepMemoryEnabled?: boolean;
    learnFromMessagingUsage?: boolean;
    readonly runDailyReview?: boolean;
  }) => Promise<AppSnapshot>;
  clearAllMemories: () => Promise<AppSnapshot>;

  updateDictationConfig: (patch: Partial<DictationRuntimeState>) => Promise<AppSnapshot>;
  advanceOnboarding: (step: OnboardingStep) => Promise<AppSnapshot>;
  grantPermission: (target: PermissionTarget) => Promise<AppSnapshot>;
  repairStalePermission: () => Promise<AppSnapshot>;
  triggerDictationTest: (phase: HudPhase) => Promise<AppSnapshot>;
  listAudioDevices?: () => Promise<readonly AudioInputDeviceInfo[]>;
  startLiveDictation?: (
    deviceUid?: string | null,
    insertText?: boolean,
    suppressHud?: boolean,
  ) => Promise<AppSnapshot>;
  stopLiveDictation?: (insertText?: boolean) => Promise<LiveDictationResult>;
  cancelLiveDictation?: () => Promise<AppSnapshot>;
  playSoundCue?: (cue: SoundCueId) => Promise<void>;
  openMainFromTray?: (targetScreen?: ScreenId) => Promise<void>;
  getDictationShortcutStatus?: () => Promise<DictationShortcutStatus>;
  bindDictationShortcut?: () => Promise<DictationShortcutStatus>;
  previewDictationHud?: () => Promise<void>;
  startMicMonitor?: (deviceUid?: string | null) => Promise<void>;
  stopMicMonitor?: () => Promise<void>;
  getMicLevelSnapshot?: () => Promise<MicLevelSample | null>;
  onMicLevel?: (listener: (sample: MicLevelSample) => void) => () => void;

  hermesListConversations?: () => Promise<readonly HermesConversationSummary[]>;
  hermesGetConversation?: (conversationId: string) => Promise<HermesConversationDetail>;
  hermesCreateConversation?: (
    title?: string | null,
    channel?: HermesConversationChannel,
    options?: { readonly model?: string | null; readonly providerId?: string | null },
  ) => Promise<HermesConversationDetail>;
  hermesSendMessage?: (
    conversationId: string | null,
    prompt: string,
    attachments?: readonly HermesChatAttachmentInput[],
    options?: { readonly model?: string | null; readonly providerId?: string | null },
  ) => Promise<HermesConversationDetail>;
  hermesSetConversationModel?: (
    conversationId: string,
    providerId: string,
    model: string,
  ) => Promise<HermesConversationSummary>;
  hermesReadDroppedAttachments?: (
    paths: readonly string[],
  ) => Promise<readonly HermesChatAttachmentInput[]>;
  hermesCancelMessage?: (conversationId: string) => Promise<void>;
  hermesRenameConversation?: (
    conversationId: string,
    title: string,
  ) => Promise<HermesConversationSummary>;
  hermesSetConversationWorkdir?: (
    conversationId: string,
    workingDir: string | null,
  ) => Promise<HermesConversationSummary>;
  hermesDeleteConversation?: (conversationId: string) => Promise<void>;
  hermesGenerateConversationTitle?: (conversationId: string) => Promise<HermesConversationSummary>;
  hermesListSlashCommands?: () => Promise<readonly SlashCommandDescriptor[]>;
  hermesExecuteSlashCommand?: (
    conversationId: string | null,
    input: string,
  ) => Promise<SlashCommandExecutionResult>;
  onChatStream?: (listener: (event: HermesChatStreamEvent) => void) => () => void;
  onChatConversationsUpdated?: (
    listener: (event: { readonly conversationId: string; readonly channel?: string }) => void,
  ) => () => void;
  onVoiceDispatched?: (
    listener: (event: BridgeEventMap['dictator-liberated://voice-dispatched']) => void,
  ) => () => void;
  onLiveTranscript?: (
    listener: (event: BridgeEventMap['dictator-liberated://live-transcript']) => void,
  ) => () => void;
  onChatInsertDraft?: (
    listener: (event: BridgeEventMap['dictator-liberated://chat-insert-draft']) => void,
  ) => () => void;
  hermesGetQueuedMessages?: (conversationId: string) => Promise<readonly HermesQueuedMessage[]>;
  hermesRemoveQueuedMessage?: (
    conversationId: string,
    queueId: string,
  ) => Promise<readonly HermesQueuedMessage[]>;
  hermesClearQueuedMessages?: (conversationId: string) => Promise<readonly HermesQueuedMessage[]>;
  hermesDrainQueuedMessages?: (
    conversationId: string,
    queueId?: string | null,
  ) => Promise<readonly HermesQueuedMessage[]>;
  onChatQueueUpdated?: (listener: (event: HermesChatQueueUpdatedEvent) => void) => () => void;

  checkUpdates: () => Promise<AppSnapshot>;
  installAppUpdate: () => Promise<AppSnapshot>;
  triggerAgentUpdate: () => Promise<AppSnapshot>;
  setUpdatePrefs: (patch: {
    nightlyAutoAgentUpdate?: boolean;
    autoInstallAppUpdates?: boolean;
  }) => Promise<AppSnapshot>;
  exportDiagnosticsBundle: () => Promise<AppSnapshot>;
  setSetupLabScenario: (scenario: SetupLabScenarioId) => Promise<AppSnapshot>;
  setSetupLabSpeed: (speed: 1 | 5 | 20) => Promise<AppSnapshot>;
}
