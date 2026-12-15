import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { SUPPORTED_LOCALES, type SupportedLocale } from '@dictator-liberated/i18n';
import type { ThemeMode } from '@dictator-liberated/design-tokens';
import type {
  AgentProfileFileInfo,
  AgentProfileFiles,
  AgentProfileTarget,
  AppSnapshot,
  BotFatherStatus,
  BridgeEventMap,
  BridgeEventName,
  DesktopSettings,
  DictationRuntimeState,
  DictationShortcutStatus,
  EvalSuiteSummary,
  GraphicsAccelerationMode,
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
  HermesToolInvocationStatus,
  HermesToolSource,
  HostDesktopState,
  HostMcpServer,
  HostScriptPolicyItem,
  HudSnapPosition,
  IncidentItem,
  McpServerFormInput,
  McpServerTestResult,
  MemoryKind,
  MemoryState,
  ModelConfigState,
  ModelDescriptor,
  MtprotoAccountStatus,
  MtprotoAuthStep,
  OobeStatusState,
  OptionalAdapterStatus,
  OverlayTransparencyMode,
  PairingSealState,
  PendingSecretRequest,
  PluginsState,
  PolicyRuleDecision,
  PresencePrefs,
  ProtocolFamily,
  ProviderAccount,
  ProviderKind,
  ProvisioningState,
  ReasoningEffort,
  ReplyToastPayload,
  RuntimeConfirmRequest,
  SavedMemoryItem,
  ScreenId,
  ScreenStateMap,
  SecretsVaultState,
  DictatorLiberatedBridge,
  SetupLabScenarioId,
  SlashCommandDescriptor,
  SlashCommandExecutionResult,
  SoundCueId,
  StorageMigrationState,
  StoredSecretSlot,
  VoiceShortcutTarget,
  TelegramActivityEntry,
  TelegramPermissionsPolicy,
  TrayVisualState,
  UpdatesDiagnosticsState,
  VmAddonItem,
  VmPhase,
  VmProcessInfo,
  VmSharedFolder,
  VmStats,
  VmTtyExecResult,
} from './types';
import type { MotionPreference } from '../theme';
import type { HudNoticeKind, HudPhase, HudPosition, HudProcessingStyle } from '../components/hud/types';
import type {
  ModifierSide,
  OnboardingStep,
  PermissionStatus,
  PermissionTarget,
  ShortcutBinding,
  ShortcutMode,
  SpeechEngineId,
} from '../components/onboarding/types';

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null;
}

function asString(value: unknown, fallback = ''): string {
  return typeof value === 'string' ? value : fallback;
}

function asNumber(value: unknown, fallback = 0): number {
  return typeof value === 'number' && Number.isFinite(value) ? value : fallback;
}

function asBoolean(value: unknown, fallback = false): boolean {
  return typeof value === 'boolean' ? value : fallback;
}

function isFrontendSnapshot(raw: unknown): raw is AppSnapshot {
  if (!isRecord(raw)) {
    return false;
  }
  return (
    isRecord(raw.activeStates) &&
    isRecord(raw.vm) &&
    isRecord(raw.botFather) &&
    isRecord(raw.models) &&
    isRecord(raw.secrets) &&
    isRecord(raw.plugins) &&
    isRecord(raw.memory) &&
    isRecord(raw.dictation) &&
    isRecord(raw.updates) &&
    isRecord(raw.oobe)
  );
}

function asSupportedLocale(raw: unknown, fallback: SupportedLocale): SupportedLocale {
  if (typeof raw === 'string' && (SUPPORTED_LOCALES as readonly string[]).includes(raw)) {
    return raw as SupportedLocale;
  }
  return fallback;
}

function asThemeMode(raw: unknown, fallback: ThemeMode): ThemeMode {
  if (raw === 'light' || raw === 'dark' || raw === 'system') {
    return raw;
  }
  return fallback;
}

function asVmPhase(raw: unknown, fallback: VmPhase): VmPhase {
  if (
    raw === 'NotProvisioned' ||
    raw === 'Stopped' ||
    raw === 'Provisioning' ||
    raw === 'InstallingPlugin' ||
    raw === 'Starting' ||
    raw === 'Ready' ||
    raw === 'Failed'
  ) {
    return raw;
  }
  return fallback;
}

function mapPairingSeal(paired: boolean, rawState: unknown): PairingSealState {
  if (paired || rawState === 'Paired') {
    return 'Paired';
  }
  if (rawState === 'Unverified' || rawState === 'Tampered') {
    return 'Unverified';
  }
  return 'Unpaired';
}

const VALID_MTPROTO_AUTH_STEPS: ReadonlySet<MtprotoAuthStep> = new Set([
  'disconnected',
  'qr-ready',
  'awaiting-phone',
  'awaiting-code',
  'awaiting-2fa',
  'connected',
  'flood-wait',
  'error',
]);

function normalizeMtprotoAuthStep(raw: unknown, fallback: MtprotoAuthStep = 'disconnected'): MtprotoAuthStep {
  if (typeof raw !== 'string') return fallback;
  const normalized = raw.trim().toLowerCase().replace(/_/g, '-');
  if (normalized === 'awaiting2fa') {
    return 'awaiting-2fa';
  }
  if (VALID_MTPROTO_AUTH_STEPS.has(normalized as MtprotoAuthStep)) {
    return normalized as MtprotoAuthStep;
  }
  return fallback;
}

function mapRuleDecision(raw: unknown, fallback: PolicyRuleDecision = 'confirm'): PolicyRuleDecision {
  if (typeof raw !== 'string') return fallback;
  const lower = raw.toLowerCase();
  if (lower === 'allow') return 'allow';
  if (lower === 'deny' || lower === 'block') return 'deny';
  if (lower === 'confirm' || lower === 'ask') return 'confirm';
  return fallback;
}

function mapPermissionStatus(raw: unknown, fallback: PermissionStatus = 'pending'): PermissionStatus {
  if (typeof raw !== 'string') return fallback;
  const lower = raw.toLowerCase();
  if (lower === 'granted' || lower === 'allowed') return 'granted';
  if (lower === 'denied') return 'denied';
  if (lower === 'stale' || lower === 'revoked') return 'stale';
  if (lower === 'optional') return 'optional';
  return 'pending';
}

const CANONICAL_MODIFIER_ORDER = ['Ctrl', 'Alt', 'Shift', 'Super', 'Fn'] as const;

function normalizeModifierToken(token: string): string | null {
  switch (token.trim().toLowerCase()) {
    case 'ctrl':
    case 'control':
      return 'Ctrl';
    case 'alt':
    case 'option':
      return 'Alt';
    case 'shift':
      return 'Shift';
    case 'super':
    case 'meta':
    case 'cmd':
    case 'command':
    case 'win':
      return 'Super';
    case 'fn':
      return 'Fn';
    default:
      return null;
  }
}

function splitShortcutLabel(raw: string): { mods: string[]; baseKey: string } {
  const modSet = new Set<string>();
  let baseKey = '';
  for (const part of raw.split('+')) {
    const trimmed = part.trim();
    if (!trimmed) continue;
    const mod = normalizeModifierToken(trimmed);
    if (mod) {
      modSet.add(mod);
    } else {
      baseKey = trimmed;
    }
  }
  const mods = CANONICAL_MODIFIER_ORDER.filter((m) => modSet.has(m));
  return { mods, baseKey };
}

function mapShortcutFromRust(raw: unknown, fallback: ShortcutBinding): ShortcutBinding {
  if (!isRecord(raw)) return fallback;
  if (typeof raw.key === 'string' && Array.isArray(raw.modifiers)) {
    const rawBinding = raw as unknown as ShortcutBinding;
    if (rawBinding.isModifierOnly) {
      const parsed = splitShortcutLabel(rawBinding.key);
      return {
        ...rawBinding,
        key: parsed.mods[0] ?? (parsed.baseKey || rawBinding.key.trim() || 'Alt'),
        modifiers: [],
      };
    }
    const parsed = splitShortcutLabel(rawBinding.key);
    const modSet = new Set<string>(parsed.mods);
    for (const m of rawBinding.modifiers) {
      if (typeof m === 'string') {
        const norm = normalizeModifierToken(m);
        if (norm) modSet.add(norm);
      }
    }
    const mods = CANONICAL_MODIFIER_ORDER.filter((m) => modSet.has(m));
    return {
      ...rawBinding,
      key: parsed.baseKey || rawBinding.key.trim(),
      modifiers: mods,
    };
  }
  const ctrl = asBoolean(raw.ctrl, false);
  const alt = asBoolean(raw.alt, false);
  const shift = asBoolean(raw.shift, false);
  const superKey = asBoolean(raw.super_key ?? raw.superKey, false);
  const fnKey = asBoolean(raw.fn_key ?? raw.fnKey, false);
  const keyCode = typeof raw.key_code === 'number' ? raw.key_code : null;
  const displayLabel = asString(raw.display_label ?? raw.displayLabel, '');
  const isModifierOnly = keyCode === null;

  const parsed = splitShortcutLabel(displayLabel);
  const modSet = new Set<string>(parsed.mods);
  if (ctrl) modSet.add('Ctrl');
  if (alt) modSet.add('Alt');
  if (shift) modSet.add('Shift');
  if (superKey) modSet.add('Super');
  if (fnKey) modSet.add('Fn');
  const mods = CANONICAL_MODIFIER_ORDER.filter((m) => modSet.has(m));

  const rawSide = asString(
    alt ? raw.alt_side : ctrl ? raw.ctrl_side : shift ? raw.shift_side : raw.super_side,
    'either',
  ).toLowerCase();
  const side: ModifierSide =
    rawSide === 'left' ? 'Left' : rawSide === 'right' ? 'Right' : 'Either';

  if (isModifierOnly) {
    const primaryKey = mods[0] ?? (parsed.baseKey || displayLabel || 'Alt');
    return {
      key: primaryKey,
      modifiers: [],
      side,
      isModifierOnly: true,
    };
  }

  return {
    key: parsed.baseKey || (keyCode !== null ? String(keyCode) : ''),
    modifiers: mods,
    side,
    isModifierOnly: false,
  };
}

function mapShortcutToRust(binding: ShortcutBinding): Record<string, unknown> {
  const parsed = splitShortcutLabel(binding.key);
  const modSet = new Set<string>(parsed.mods);
  for (const m of binding.modifiers) {
    const norm = normalizeModifierToken(m);
    if (norm) modSet.add(norm);
  }
  const canonicalMods = CANONICAL_MODIFIER_ORDER.filter((m) => modSet.has(m));
  const cleanKey =
    parsed.baseKey ||
    (binding.isModifierOnly ? (canonicalMods[0] ?? binding.key.trim()) : binding.key.trim());
  const cleanKeyLower = cleanKey.toLowerCase();
  const sideLower = binding.side.toLowerCase();
  const ctrl = modSet.has('Ctrl') || (binding.isModifierOnly && cleanKeyLower === 'ctrl');
  const alt = modSet.has('Alt') || (binding.isModifierOnly && cleanKeyLower === 'alt');
  const shift = modSet.has('Shift') || (binding.isModifierOnly && cleanKeyLower === 'shift');
  const superKey = modSet.has('Super') || (binding.isModifierOnly && cleanKeyLower === 'super');
  const fnKey = modSet.has('Fn') || (binding.isModifierOnly && cleanKeyLower === 'fn');

  const fnMatch = /^F([1-9]|1[0-9]|20)$/i.exec(cleanKey);
  const keyCode = binding.isModifierOnly
    ? null
    : cleanKey === 'Escape'
      ? 0x1b
      : cleanKey === 'Space'
        ? 0x20
        : fnMatch?.[1]
          ? 0x70 + (Number.parseInt(fnMatch[1], 10) - 1)
          : cleanKey.length === 1
            ? cleanKey.toUpperCase().charCodeAt(0)
            : 0x70;
  const displayLabel = binding.isModifierOnly
    ? cleanKey
    : [...canonicalMods, cleanKey].filter(Boolean).join('+');

  return {
    ctrl,
    ctrl_side: ctrl ? sideLower : 'either',
    alt,
    alt_side: alt ? sideLower : 'either',
    shift,
    shift_side: shift ? sideLower : 'either',
    super_key: superKey,
    super_side: superKey ? sideLower : 'either',
    fn_key: fnKey,
    key_code: keyCode,
    display_label: displayLabel,
  };
}

function mapVoiceShortcutTargetFromRust(
  raw: unknown,
  fallback: VoiceShortcutTarget,
): VoiceShortcutTarget {
  if (typeof raw === 'string') {
    const clean = raw.trim().toLowerCase();
    if (clean === 'insert' || clean === 'field' || clean === 'type') {
      return 'insert';
    }
    if (clean === 'chat') {
      return 'chat';
    }
  }
  return fallback;
}

function mapCancelKeyFromRust(raw: unknown, fallback: string): string {
  if (typeof raw === 'string' && raw.trim().length > 0) {
    return raw.trim();
  }
  if (isRecord(raw)) {
    const label = raw.display_label;
    if (typeof label === 'string' && label.trim().length > 0) {
      return label.trim();
    }
    const mapped = mapShortcutFromRust(raw, {
      key: fallback,
      modifiers: [],
      side: 'Either',
      isModifierOnly: false,
    });
    return mapped.isModifierOnly || mapped.modifiers.length === 0
      ? mapped.key
      : [...mapped.modifiers, mapped.key].join('+');
  }
  return fallback;
}

function mapCancelKeyToRust(cancelKey: string): Record<string, unknown> {
  const parts = cancelKey
    .split('+')
    .map((p) => p.trim())
    .filter(Boolean);
  const key = parts.length > 0 ? (parts[parts.length - 1] ?? 'Escape') : 'Escape';
  const modifiers = parts.slice(0, -1);
  return mapShortcutToRust({
    key,
    modifiers,
    side: 'Either',
    isModifierOnly: false,
  });
}

function mapShortcutModeFromRust(raw: unknown, fallback: ShortcutMode): ShortcutMode {
  if (raw === 'HoldOrDoubleTap' || raw === 'Hold' || raw === 'Tap' || raw === 'DoubleTap') {
    return raw;
  }
  if (typeof raw !== 'string') return fallback;
  switch (raw.toLowerCase()) {
    case 'hold':
      return 'Hold';
    case 'tap':
      return 'Tap';
    case 'double_tap':
    case 'doubletap':
      return 'DoubleTap';
    case 'hold_or_double_tap':
    case 'holdordoubletap':
    default:
      return 'HoldOrDoubleTap';
  }
}

function mapShortcutModeToRust(mode: ShortcutMode): string {
  switch (mode) {
    case 'Hold':
      return 'hold';
    case 'Tap':
      return 'tap';
    case 'DoubleTap':
      return 'double_tap';
    case 'HoldOrDoubleTap':
    default:
      return 'hold_or_double_tap';
  }
}

function mapEngineFromRust(raw: unknown, fallback: SpeechEngineId): SpeechEngineId {
  if (raw === 'auto' || raw === 'os-streaming' || raw === 'vm-whisper') {
    return raw;
  }
  if (typeof raw !== 'string') return fallback;
  switch (raw.toLowerCase()) {
    case 'os':
    case 'os_streaming':
      return 'os-streaming';
    case 'whisper':
    case 'vm_whisper':
      return 'vm-whisper';
    default:
      return 'auto';
  }
}

function mapEngineToRust(engine: SpeechEngineId): string {
  switch (engine) {
    case 'os-streaming':
      return 'os';
    case 'vm-whisper':
      return 'whisper';
    case 'auto':
    default:
      return 'auto';
  }
}

function mapHudPhaseFromRust(raw: unknown, fallback: HudPhase): HudPhase {
  if (
    raw === 'hidden-armed' ||
    raw === 'listening' ||
    raw === 'transcribing' ||
    raw === 'cleanup' ||
    raw === 'insertion' ||
    raw === 'error-silence'
  ) {
    return raw;
  }
  if (typeof raw !== 'string') return fallback;
  switch (raw.toLowerCase()) {
    case 'listening':
      return 'listening';
    case 'transcribing':
      return 'transcribing';
    case 'cleanup':
    case 'processing':
      return 'cleanup';
    case 'insertion':
    case 'done':
    case 'inserted':
      return 'insertion';
    case 'error':
    case 'error_silence':
    case 'silence':
      return 'error-silence';
    case 'hidden':
    case 'armed':
    case 'hidden_armed':
    default:
      return 'hidden-armed';
  }
}

function mapHudPhaseToAction(phase: HudPhase): string {
  switch (phase) {
    case 'listening':
      return 'listening';
    case 'transcribing':
      return 'transcribing';
    case 'cleanup':
      return 'cleanup';
    case 'insertion':
      return 'insertion';
    case 'error-silence':
      return 'error';
    case 'hidden-armed':
      return 'hide';
    default:
      return 'reset';
  }
}

function mapBotPollingState(raw: unknown, fallback: BotFatherStatus['pollingState']): BotFatherStatus['pollingState'] {
  if (typeof raw !== 'string') return fallback;
  const lower = raw.trim().toLowerCase();
  if (lower === 'polling' || lower === 'active') return 'Polling';
  if (lower === 'validating') return 'Validating';
  if (lower === 'backoff') return 'Backoff';
  if (lower === 'failed' || lower === 'error') return 'Failed';
  if (lower === 'off' || lower === 'idle' || lower === 'stopped') return 'Off';
  return fallback;
}

const PROVISIONING_STEP_ORDER = [
  'Download',
  'Unpack',
  'Boot',
  'Agent',
  'Tools',
  'Toolbox',
  'Memory',
  'Warmup',
  'Start',
] as const;

function mapProvisioningStepIndex(rawStep: unknown, fallback: number): number {
  if (typeof rawStep === 'number' && Number.isFinite(rawStep)) {
    return rawStep;
  }
  if (typeof rawStep === 'string') {
    const lower = rawStep.trim().toLowerCase();
    const idx = PROVISIONING_STEP_ORDER.findIndex((s) => s.toLowerCase() === lower);
    if (idx >= 0) {
      return idx + 1;
    }
    const parsed = Number(rawStep);
    if (Number.isFinite(parsed)) {
      return parsed;
    }
  }
  return fallback;
}

function mapOnboardingStepFromRust(raw: unknown, fallback: OnboardingStep): OnboardingStep {
  if (
    raw === 'step1' ||
    raw === 'step2' ||
    raw === 'step3' ||
    raw === 'step4' ||
    raw === 'step5' ||
    raw === 'revoked-mid-use'
  ) {
    return raw;
  }
  if (typeof raw !== 'string') return fallback;
  switch (raw.toLowerCase()) {
    case 'intro':
      return 'step1';
    case 'permissions':
      return 'step2';
    case 'speech':
      return 'step3';
    case 'try_it':
    case 'tryit':
      return 'step4';
    case 'ready':
      return 'step5';
    default:
      return fallback;
  }
}

function mapOnboardingStepToRust(step: OnboardingStep): string {
  switch (step) {
    case 'step1':
      return 'intro';
    case 'step2':
    case 'revoked-mid-use':
      return 'permissions';
    case 'step3':
      return 'speech';
    case 'step4':
      return 'try_it';
    case 'step5':
      return 'ready';
  }
}

function mapProcessingStyleFromRust(raw: unknown, fallback: HudProcessingStyle): HudProcessingStyle {
  if (raw === 'Flow' || raw === 'Pulse' || raw === 'Sweep') return raw;
  if (typeof raw !== 'string') return fallback;
  switch (raw.toLowerCase()) {
    case 'pulse':
      return 'Pulse';
    case 'sweep':
      return 'Sweep';
    case 'flow':
    default:
      return 'Flow';
  }
}

function mapHudPositionFromRust(raw: unknown, fallback: HudPosition): HudPosition {
  if (raw === 'top' || raw === 'bottom' || raw === 'caret') return raw;
  if (typeof raw !== 'string') return fallback;
  switch (raw.toLowerCase()) {
    case 'bottom':
      return 'bottom';
    case 'caret':
      return 'caret';
    case 'top':
      return 'top';
    default:
      return fallback;
  }
}

function mapMemoryKindFromRust(raw: unknown): MemoryKind {
  if (typeof raw !== 'string') return 'Fact';
  switch (raw.trim().toLowerCase()) {
    case 'profile':
      return 'Profile';
    case 'preference':
      return 'Preference';
    case 'person':
      return 'Person';
    case 'project':
      return 'Project';
    case 'routine':
      return 'Routine';
    case 'fact':
    default:
      return 'Fact';
  }
}

function formatRelativeMemoryAge(raw: unknown): string {
  if (typeof raw !== 'string') return '';
  const trimmed = raw.trim();
  if (!trimmed) return '';
  const ms = Date.parse(trimmed);
  if (!Number.isFinite(ms)) return trimmed;
  const diffSec = Math.max(0, Math.floor((Date.now() - ms) / 1000));
  if (diffSec < 60) return 'just now';
  if (diffSec < 3600) return `${Math.floor(diffSec / 60)}m ago`;
  if (diffSec < 86_400) return `${Math.floor(diffSec / 3600)}h ago`;
  if (diffSec < 30 * 86_400) return `${Math.floor(diffSec / 86_400)}d ago`;
  return new Date(ms).toISOString().slice(0, 10);
}

function mapRustSectionToScreenId(raw: unknown, fallback: ScreenId): ScreenId {
  if (typeof raw !== 'string') return fallback;
  const s = raw.trim();
  if (s.startsWith('screen-')) {
    return s as ScreenId;
  }
  switch (s.toLowerCase()) {
    case 'home':
      return 'screen-home';
    case 'chat':
      return 'screen-chat';
    case 'models':
    case 'model':
      return 'screen-model';
    case 'messaging':
      return 'screen-messaging';
    case 'dictation':
      return 'screen-dictation';
    case 'computer':
      return 'screen-computer';
    case 'plugins':
      return 'screen-plugins';
    case 'memory':
      return 'screen-memory';
    case 'host_desktop':
    case 'host-desktop':
      return 'screen-host-desktop';
    case 'secrets':
      return 'screen-secrets';
    case 'updates':
      return 'screen-updates';
    case 'tray':
      return 'screen-tray';
    default:
      return fallback;
  }
}

function mapInstallStrategyFromRust(
  raw: unknown,
): UpdatesDiagnosticsState['installStrategy'] {
  if (
    raw === 'windows-exe' ||
    raw === 'windows-msi' ||
    raw === 'linux-deb' ||
    raw === 'linux-rpm' ||
    raw === 'manual-release-page'
  ) {
    return raw;
  }
  return null;
}

const VALID_HUD_SNAP_POSITIONS: ReadonlySet<string> = new Set([
  'top-left',
  'top-center',
  'top-right',
  'center-left',
  'center',
  'center-right',
  'bottom-left',
  'bottom-center',
  'bottom-right',
]);

function normalizeHudSnapAlias(raw: string): HudSnapPosition | null {
  const normalized = raw.trim().toLowerCase().replace(/_/g, '-');
  if (VALID_HUD_SNAP_POSITIONS.has(normalized)) {
    return normalized as HudSnapPosition;
  }
  switch (normalized) {
    case 'top':
      return 'top-center';
    case 'bottom':
    case 'caret':
    case 'hidden':
      return 'bottom-center';
    case 'left':
      return 'center-left';
    case 'right':
      return 'center-right';
    default:
      return null;
  }
}

function mapHudSnapPositionFromRust(
  rawSnap: unknown,
  rawPos: unknown,
  fallback: HudSnapPosition,
): HudSnapPosition {
  if (typeof rawSnap === 'string') {
    const mapped = normalizeHudSnapAlias(rawSnap);
    if (mapped) return mapped;
  }
  if (typeof rawPos === 'string') {
    const mapped = normalizeHudSnapAlias(rawPos);
    if (mapped) return mapped;
  }
  return fallback;
}

function mapHudPlacementFromRust(
  rawPos: unknown,
  rawPlacement: unknown,
  fallback: DictationRuntimeState['hudPlacement'],
): DictationRuntimeState['hudPlacement'] {
  if (typeof rawPos === 'string' && rawPos.toLowerCase() === 'hidden') return 'hidden';
  if (typeof rawPos === 'string' && rawPos.toLowerCase() === 'bottom') return 'bottom';
  if (typeof rawPlacement === 'string') {
    const lower = rawPlacement.toLowerCase();
    if (lower === 'inside_top_bar' || lower === 'inside-bar') return 'inside-bar';
    if (lower === 'below_top_bar' || lower === 'below-bar') return 'below-bar';
  }
  return fallback;
}

function mapProviderKind(id: string, rawKind: string): ProviderKind {
  switch (id) {
    case 'normahub':
    case 'normahub.cc':
      return 'normahub';
    case 'openrouter':
      return 'openrouter';
    case 'anthropic':
      return 'anthropic';
    case 'openai':
      return 'openai';
    case 'xai':
      return 'xai';
    case 'ollama-cloud':
      return 'ollama-cloud';
    case 'ollama':
    case 'local-ollama':
      return 'local-ollama';
    case 'lm-studio':
    case 'lmstudio':
    case 'local-lmstudio':
      return 'local-lmstudio';
    case 'omniroute':
    case 'local-omniroute':
      return 'local-omniroute';
    default:
      if (rawKind === 'local') return 'local-ollama';
      return 'custom-endpoint';
  }
}

function mapLocalProviderId(kind: 'local-ollama' | 'local-lmstudio' | 'local-omniroute'): string {
  switch (kind) {
    case 'local-ollama':
      return 'ollama';
    case 'local-lmstudio':
      return 'lm-studio';
    case 'local-omniroute':
      return 'omniroute';
  }
}

function normalizeProviderAccounts(rawList: unknown): readonly ProviderAccount[] {
  if (!Array.isArray(rawList)) return [];
  return rawList.filter(isRecord).map((item) => {
    const id = asString(item.id);
    const kindStr = asString(item.kind);
    const kind = mapProviderKind(id, kindStr);
    const authMethod: ProviderAccount['authMethod'] =
      kindStr === 'oauth'
        ? 'oauth-pkce'
        : kindStr === 'local'
          ? 'local-loopback'
          : kindStr === 'custom'
            ? 'custom-endpoint'
            : 'api-key';
    const rawDialect = asString(item.dialect, 'auto').toLowerCase();
    const protocol: ProtocolFamily =
      rawDialect === 'responses'
        ? 'responses'
        : rawDialect === 'chatcompletions' || rawDialect === 'chat-completions'
          ? 'chat-completions'
          : 'auto';
    const modelStr =
      typeof item.model === 'string' && item.model.trim().length > 0 ? item.model.trim() : null;
    const rawSuggestedSource = item.suggestedModels ?? item.suggested_models;
    const rawSuggested = Array.isArray(rawSuggestedSource)
      ? rawSuggestedSource.filter((m): m is string => typeof m === 'string' && m.trim().length > 0)
      : [];
    const suggestedModels = modelStr
      ? [modelStr, ...rawSuggested.filter((m) => m !== modelStr)]
      : rawSuggested.length > 0
        ? rawSuggested
        : undefined;

    return {
      id,
      kind,
      displayName: asString(item.display_name ?? item.displayName, id),
      connected: asBoolean(item.connected, false),
      active: asBoolean(item.active, false),
      authMethod,
      baseUrl: typeof item.base_url === 'string' ? item.base_url : undefined,
      protocol,
      ...(suggestedModels ? { suggestedModels } : {}),
      lastError: typeof item.last_error === 'string' ? item.last_error : undefined,
    };
  });
}

const VALID_REASONING_EFFORTS: ReadonlySet<ReasoningEffort> = new Set([
  'none',
  'minimal',
  'low',
  'medium',
  'high',
  'extra-high',
  'max',
]);

function asReasoningEffort(raw: unknown): ReasoningEffort | null {
  if (typeof raw !== 'string') return null;
  const normalized = raw.trim().toLowerCase().replace(/_/g, '-');
  return VALID_REASONING_EFFORTS.has(normalized as ReasoningEffort)
    ? (normalized as ReasoningEffort)
    : null;
}

function normalizePausedStage(raw: unknown): ProvisioningState['pausedStage'] {
  if (typeof raw !== 'string') return null;
  const lower = raw.trim().toLowerCase();
  if (lower === 'provisioning') return 'provisioning';
  if (lower === 'starting') return 'starting';
  if (lower === 'installing-plugin' || lower === 'installing_plugin') return 'installing-plugin';
  return null;
}

function classifyToolSource(
  toolName: string,
  rawSource?: unknown,
  rawMcpServer?: unknown,
): { readonly source: HermesToolSource; readonly mcpServer: string | null } {
  const lower = toolName.trim().toLowerCase();
  const explicitMcp = typeof rawMcpServer === 'string' && rawMcpServer.trim().length > 0
    ? rawMcpServer.trim()
    : null;
  if (typeof rawSource === 'string') {
    const s = rawSource.trim().toLowerCase();
    if (s === 'dictator_liberated_mcp' || s === 'dictator-liberated-mcp') {
      return { source: 'dictator_liberated_mcp', mcpServer: explicitMcp ?? 'dictator_liberated_host_bridge' };
    }
    if (s === 'standard') {
      return { source: 'standard', mcpServer: explicitMcp };
    }
  }
  const isDictatorLiberatedMcp =
    lower.startsWith('mcp__dictator_liberated_host_bridge__') ||
    lower.startsWith('dictator_liberated_host_bridge:') ||
    lower.startsWith('dictator_liberated_') ||
    lower.startsWith('telegram_') ||
    lower.startsWith('memory_') ||
    lower === 'web_search' ||
    lower === 'web_fetch' ||
    lower === 'webfetch' ||
    lower === 'widget_create' ||
    lower === 'widget_update' ||
    lower === 'widget_send_file' ||
    lower === 'widget_expand_history' ||
    explicitMcp === 'dictator_liberated_host_bridge';

  return isDictatorLiberatedMcp
    ? { source: 'dictator_liberated_mcp', mcpServer: explicitMcp ?? 'dictator_liberated_host_bridge' }
    : { source: 'standard', mcpServer: explicitMcp };
}

function normalizeToolInvocation(raw: unknown): HermesToolInvocation | null {
  if (!isRecord(raw)) return null;
  const toolName = asString(raw.toolName ?? raw.tool_name ?? raw.name);
  if (!toolName) return null;
  const { source, mcpServer } = classifyToolSource(
    toolName,
    raw.source,
    raw.mcpServer ?? raw.mcp_server,
  );
  const rawStatus = asString(raw.status, 'running').toLowerCase();
  const status: HermesToolInvocationStatus =
    rawStatus === 'awaiting_approval' || rawStatus === 'awaiting-approval'
      ? 'awaiting_approval'
      : rawStatus === 'completed' || rawStatus === 'done'
        ? 'completed'
        : rawStatus === 'error' || rawStatus === 'failed'
          ? 'error'
          : 'running';
  const finishedRaw = raw.finishedAtMs ?? raw.finished_at_ms;
  return {
    id: asString(raw.id, `tool-${Date.now()}`),
    toolName,
    displayName: asString(raw.displayName ?? raw.display_name, toolName),
    source,
    mcpServer,
    status,
    startedAtMs: asNumber(raw.startedAtMs ?? raw.started_at_ms, Date.now()),
    finishedAtMs: typeof finishedRaw === 'number' && Number.isFinite(finishedRaw) ? finishedRaw : null,
    summary: typeof (raw.summary) === 'string' ? raw.summary : null,
    isError: asBoolean(raw.isError ?? raw.is_error, status === 'error'),
  };
}

function normalizeAttachmentSummary(raw: unknown): HermesChatAttachmentSummary | null {
  if (!isRecord(raw)) return null;
  const name = asString(raw.name);
  if (!name) return null;
  const rawKind = asString(raw.kind, 'file').toLowerCase();
  const mimeType = asString(raw.mimeType ?? raw.mime_type, 'application/octet-stream');
  const kind: HermesChatAttachmentSummary['kind'] =
    rawKind === 'image' || mimeType.startsWith('image/') ? 'image' : 'file';
  const preview = raw.previewDataUrl ?? raw.preview_data_url;
  return {
    id: asString(raw.id, `att-${name}`),
    name,
    mimeType,
    sizeBytes: asNumber(raw.sizeBytes ?? raw.size_bytes, 0),
    kind,
    previewDataUrl: typeof preview === 'string' ? preview : null,
  };
}

function normalizeContextUsage(raw: unknown): HermesContextUsage | null {
  if (!isRecord(raw)) return null;
  const contextWindow = Math.max(1, asNumber(raw.contextWindow ?? raw.context_window, 128000));
  const promptTokens = Math.max(0, asNumber(raw.promptTokens ?? raw.prompt_tokens, 0));
  const completionTokens = Math.max(0, asNumber(raw.completionTokens ?? raw.completion_tokens, 0));
  const usedTokens = Math.max(
    0,
    asNumber(raw.usedTokens ?? raw.used_tokens, promptTokens + completionTokens),
  );
  const remainingTokens = Math.max(
    0,
    asNumber(raw.remainingTokens ?? raw.remaining_tokens, Math.max(0, contextWindow - usedTokens)),
  );
  return {
    usedTokens,
    promptTokens,
    completionTokens,
    contextWindow,
    remainingTokens,
    estimated: asBoolean(raw.estimated, false),
  };
}

function normalizeChatStreamEvent(raw: unknown): HermesChatStreamEvent | null {
  if (!isRecord(raw)) return null;
  const cancelled = asBoolean(raw.cancelled, false);
  const error = typeof raw.error === 'string' ? raw.error : null;
  const done = asBoolean(raw.done, cancelled || Boolean(error));
  const toolInvocation = normalizeToolInvocation(raw.toolInvocation ?? raw.tool_invocation);
  const contextUsage = normalizeContextUsage(raw.contextUsage ?? raw.context_usage);
  const title = typeof raw.title === 'string' ? raw.title : null;
  const rawReasoning = raw.reasoningDelta ?? raw.reasoning_delta;
  const reasoningDelta = typeof rawReasoning === 'string' && rawReasoning.length > 0 ? rawReasoning : null;
  return {
    conversationId: asString(raw.conversationId ?? raw.conversation_id),
    messageId: asString(raw.messageId ?? raw.message_id),
    delta: asString(raw.delta),
    ...(reasoningDelta !== null ? { reasoningDelta } : {}),
    done,
    error,
    cancelled,
    toolInvocation,
    contextUsage,
    title,
  };
}

function normalizeModelDescriptors(rawList: unknown): readonly ModelDescriptor[] {
  if (!Array.isArray(rawList)) return [];
  return rawList.filter(isRecord).map((item) => {
    const id = asString(item.id);
    const providerId = asString(item.provider_id ?? item.providerId);
    const supportsReasoning = asBoolean(
      item.supports_reasoning ?? item.supportsReasoningEffort,
      false,
    );
    const rawEfforts = item.supported_efforts ?? item.supportedEfforts;
    const supportedEfforts = Array.isArray(rawEfforts)
      ? rawEfforts
          .map((e) => asReasoningEffort(e))
          .filter((e): e is ReasoningEffort => e !== null)
      : undefined;
    const defaultEffort = asReasoningEffort(item.default_effort ?? item.defaultEffort);
    return {
      id,
      displayName: asString(item.display_name ?? item.displayName, id),
      providerId,
      providerLabel: asString(item.provider_label ?? item.providerLabel, providerId),
      tier: supportsReasoning ? 'reasoning' : 'flagship',
      supportsReasoningEffort: supportsReasoning,
      contextWindow: asNumber(item.context_window ?? item.contextWindow, 128000),
      ...(supportedEfforts && supportedEfforts.length > 0 ? { supportedEfforts } : {}),
      ...(defaultEffort !== null ? { defaultEffort } : {}),
    };
  });
}

function normalizePendingConfirmations(rawList: unknown): readonly RuntimeConfirmRequest[] {
  if (!Array.isArray(rawList)) return [];
  return rawList.filter(isRecord).map((rec) => {
    const tokenHex = asString(rec.token_hex ?? rec.id);
    const action = asString(rec.action, 'Agent Action');
    return {
      id: tokenHex,
      title: asString(rec.title, `Confirm ${action}`),
      toolLabel: action,
      callerOrigin: 'Telegram / Agent',
      detailBody: asString(rec.detail_payload ?? rec.detailBody, action),
      allowRememberCheckbox: true,
      dualChannelActive: asBoolean(rec.allow_remote_channel, false),
      botWinnerState: 'active',
      winnerOutcome: 'pending',
      botTokenHex: tokenHex,
    };
  });
}

const EMPTY_CONFIRMATION: RuntimeConfirmRequest = {
  id: '',
  title: '',
  toolLabel: '',
  callerOrigin: '',
  detailBody: '',
  allowRememberCheckbox: false,
  dualChannelActive: false,
  botWinnerState: 'active',
  winnerOutcome: 'pending',
  botTokenHex: '',
};

/**
 * Creates a strictly neutral empty snapshot structure with zero hardcoded models,
 * zero demo credentials, and zero simulated incidents. Used strictly as the structural
 * base when normalizing partial IPC payloads from the live Rust host.
 */
const DEFAULT_EMPTY_DICTATION: DictationRuntimeState = {
  enabled: false,
  onboardingComplete: false,
  onboardingStep: 'step1',
  microphoneStatus: 'pending',
  accessibilityStatus: 'pending',
  speechPermissionStatus: 'pending',
  shortcut: { key: 'Alt', modifiers: [], side: 'Either', isModifierOnly: true },
  shortcutMode: 'HoldOrDoubleTap',
  cancelKey: 'Escape',
  tapOrHoldEnabled: false,
  speechEngine: 'vm-whisper',
  languagePreference: 'auto',
  whisperModel: 'base',
  whisperLanguagePacks: ['ru', 'en'],
  whisperInstalled: false,
  aiCleanupEnabled: false,
  avoidBluetoothMic: true,
  micWarmMode: 'cold',
  inputDeviceId: 'auto-builtin',
  soundEffectsEnabled: true,
  soundVolume: 50,
  muteOtherAudio: false,
  hudPosition: 'top',
  hudSnapPosition: 'bottom-center',
  hudPlacement: 'below-bar',
  processingStyle: 'Flow',
  voiceShortcutTarget: 'chat',
  liveTypingEnabled: true,
  restoreClipboard: true,
  copyOnlyMode: false,
  tapWatchdogInterrupted: false,
  hudPreviewPhase: 'hidden-armed',
  hudPreviewRms: 0,
  hudPreviewCommitted: '',
  hudPreviewVolatile: '',
  hudPreviewNoticeKind: null,
  practiceHint: 'idle',
  practiceTranscript: '',
};

const DEFAULT_DESKTOP_SETTINGS: DesktopSettings = {
  hudOverlayEnabled: true,
  confirmOverlayEnabled: true,
  replyToastEnabled: true,
  trayPopoverEnabled: true,
  overlayTransparency: 'auto',
  overlaysAlwaysOnTop: true,
  graphicsAcceleration: 'auto',
  minimizeToTray: true,
  launchAtLogin: false,
};

function normalizeOverlayTransparency(
  raw: unknown,
  fallback: OverlayTransparencyMode,
): OverlayTransparencyMode {
  if (raw === 'auto' || raw === 'transparent' || raw === 'solid') return raw;
  return fallback;
}

function normalizeGraphicsAcceleration(
  raw: unknown,
  fallback: GraphicsAccelerationMode,
): GraphicsAccelerationMode {
  if (raw === 'auto' || raw === 'hardware' || raw === 'compatibility') return raw;
  return fallback;
}

export function createEmptyProductionSnapshot(): AppSnapshot {
  return {
    locale: 'en',
    themeMode: 'system',
    motionPreference: 'system',
    reducedMotion: false,
    activeScreen: 'screen-home',
    activeStates: {
      'screen-tray': 'stopped',
      'screen-home': 'fresh',
      'screen-chat': 'empty',
      'screen-dictation': 'disabled',
      'screen-onboarding': 'step1',
      'screen-hud': 'hidden-armed',
      'screen-model': 'unconfigured',
      'screen-computer': 'running-stats',
      'screen-plugins': 'install-progress',
      'screen-memory': 'saved-memories',
      'screen-messaging': 'bot-pairing',
      'screen-host-desktop': 'os-granted',
      'screen-secrets': 'empty',
      'screen-updates': 'up-to-date',
      'screen-modals': 'host-confirm',
      'screen-flows': 'flow-pairing',
    },
    oobe: {
      showOnLaunch: false,
      completed: false,
      skipped: false,
    },
    trayVisualState: 'StoppedDimmed',
    attentionAlert: null,
    presence: {
      launchAtLogin: false,
      trayModeOnly: false,
      keepRunningInTray: false,
    },
    vm: {
      phase: 'NotProvisioned',
      uptimeSeconds: 0,
      cpuCores: 2,
      maxHostCpus: 8,
      cpuLoadPercent: 0,
      loadAverage: 0,
      ramMb: 4096,
      ramUsedMb: 0,
      maxHostRamMb: 16384,
      diskGb: 16,
      diskUsedGb: 0,
      diskAlertHigh: false,
      ballooningActive: false,
      vsock8080Healthy: false,
      vsock8642Healthy: false,
      pendingIdleRestart: false,
      processes: [],
      extraPackages: [],
      consoleLines: [],
      preResetSnapshots: [],
      storage: {
        active: false,
        locationKind: 'local',
        path: '',
        progressPercent: 0,
        usedBytes: 0,
        freeBytes: 0,
        sparseSupported: true,
        caseSensitive: true,
        unpluggedMissing: false,
        autoResumeArmed: false,
      },
      desktopInstalled: false,
      desktopTakeoverActive: false,
      desktopDetachedOpen: false,
      desktopWsBridgeUrl: null,
      activityLines: [],
    },
    provisioning: {
      active: false,
      paused: false,
      pausedStage: null,
      strategy: 'golden-fast-path',
      progressFraction: 0,
      currentStep: 0,
      totalSteps: 9,
      currentLabel: '',
      etaSeconds: null,
      steps: [],
      preflightHostsPassed: 0,
      preflightHostsTotal: 0,
    },
    models: {
      activeProviderId: null,
      primaryModelId: '',
      fastLaneModelId: null,
      autoFastLaneRouting: true,
      priorityProcessingSpeed: false,
      reasoningEffort: 'medium',
      vmInternetEnabled: true,
      autoApproveVmCommands: false,
      backgroundReportReview: true,
      dailyQuotaLimit: 500,
      dailyRequestsUsed: 0,
      autoCompactTokens: 250_000,
      backgroundMemoryHourUsed: 0,
      backgroundMemoryHourLimit: 240,
      oauthPending: false,
      oauthExpiresInSec: null,
      oauthUrl: null,
      accounts: [],
      availableModels: [],
      modelsFetchError: null,
      lastProbeResult: null,
      latestEval: null,
    },
    botFather: {
      transportKind: 'BotFatherV1',
      v2TdlibSlotReason: '',
      enabled: false,
      tokenConfigured: false,
      maskedTokenPreview: null,
      pollingState: 'Off',
      pairingSeal: 'Unpaired',
      pairingFingerprint: null,
      pairingCode: null,
      pairingCodeExpiresInSec: null,
      pairingFailuresTotal: 0,
      pairingBurned: false,
      pairedOwnerHandle: null,
      pairedOwnerChatId: null,
      conflict409Count3h: 0,
      lastConflictIso: null,
      webhookAutoReclaimed: false,
      botUsername: null,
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
      apiCredentialsConfigured: false,
      apiCredentialsSource: 'missing',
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
      maxMessagesPerRead: 25,
      readSearchRule: 'allow',
      sendMessageFileRule: 'confirm',
      savedMessagesRule: 'confirm',
      blockedChatIds: [],
      alwaysAllowedRules: [],
      autoResponder: { enabled: false, contacts: [] },
      tamperDiff: null,
    },
    telegramActivity: [],
    hostDesktop: {
      accessibilityGranted: false,
      scriptsMasterEnabled: true,
      vaultSaveError: null,
      scripts: [
        { id: 'show_notification', label: 'Show Notification', constraint: '', decision: 'allow' },
        { id: 'set_volume', label: 'Set Volume', constraint: '', decision: 'confirm' },
        { id: 'create_note', label: 'Create Note', constraint: '', decision: 'confirm' },
        { id: 'todays_events', label: "Today's Events", constraint: '', decision: 'allow' },
        { id: 'open_https_link', label: 'Open Link', constraint: '', decision: 'confirm' },
      ],
      rememberedAnswers: [],
      adapters: [],
    },
    secrets: {
      vaultUnlocked: true,
      pendingRequests: [],
      storedSecrets: [],
    },
    plugins: {
      profiles: [],
      vmServices: [],
      hostMcpServers: [],
      vmAddons: [],
      activeInstall: null,
      claudeCode: {
        installed: false,
        signedIn: false,
        version: null,
        enabled: false,
        perTaskConfirmation: true,
        allowShellCommands: false,
        modelOverride: 'default',
        allowedFolders: [],
        activeJobLabel: null,
        activeJobStep: null,
      },
      v2DesignLaneNote: '',
      phoneCallerId: '',
      phonePreCallConfirm: true,
      phoneDailyLimit: 0,
      phoneConcurrentLimit: 1,
    },
    memory: {
      deepMemoryInstalled: false,
      deepMemoryEnabled: false,
      deepMemoryFactsCount: 0,
      deepMemoryObservationsCount: 0,
      deepMemoryPendingSync: 0,
      deepMemoryLastSyncLabel: '',
      learnFromMessagingUsage: true,
      usageEvents30dCount: 0,
      lastDailyReflectionLabel: '',
      lastReflectionIso: null,
      clearGeneration: 0,
      savedMemories: [],
      lessonsAndRecipes: [],
      lastRecallQuery: '',
      lastRecallAnswer: null,
    },
    dictation: DEFAULT_EMPTY_DICTATION,
    updates: {
      appVersion: '1.0.0',
      appBuild: 1,
      gitCommit: '',
      buildDate: '',
      hostOsLabel: '',
      agentVersion: '',
      agentChannel: 'stable',
      agentUpdateAvailable: null,
      appUpdateAvailable: null,
      appUpdateBuild: null,
      downloadProgressPercent: null,
      verifyingSignatures: false,
      stagedReadyToRestart: false,
      nightlyAutoAgentUpdate: false,
      autoInstallAppUpdates: false,
      lastCheckedLabel: '',
      lastRollbackBlamedTag: null,
    },
    incidents: [],
    activeConfirmation: EMPTY_CONFIRMATION,
    pendingConfirmations: [],
    cliOAuth: {
      active: false,
      providerLabel: '',
      oneTimeCode: '',
      verificationUrl: '',
      pollElapsedSec: 0,
    },
    setupDoctor: [],
    setupLabSpeed: 1,
    setupLabScenario: 'ready-healthy',
    unsavedApiKeyDraft: '',
    lastDiagnosticsExportPath: null,
    desktopSettings: DEFAULT_DESKTOP_SETTINGS,
  };
}

/**
 * Normalizes a snapshot returned by Tauri IPC (`get_app_snapshot` or `app://snapshot-updated`).
 * Accepts either a full camelCase frontend `AppSnapshot` (used in unit tests) or the
 * snake_case Rust `commands::AppSnapshot` payload emitted by the native desktop host.
 */
export function normalizeTauriSnapshot(raw: unknown, fallback: AppSnapshot): AppSnapshot {
  if (isFrontendSnapshot(raw)) {
    return raw;
  }
  if (!isRecord(raw)) {
    return fallback;
  }

  const locale = asSupportedLocale(raw.locale, fallback.locale);
  const themeMode = asThemeMode(raw.theme ?? raw.themeMode, fallback.themeMode);
  const reducedMotion =
    typeof raw.reduce_motion === 'boolean' ? raw.reduce_motion : fallback.reducedMotion;
  const motionPreference: MotionPreference =
    typeof raw.motion_preference === 'string'
      ? raw.motion_preference.toLowerCase().includes('reduce')
        ? 'reduce'
        : raw.motion_preference.toLowerCase() === 'standard' ||
            raw.motion_preference.toLowerCase() === 'no-preference'
          ? 'standard'
          : 'system'
      : reducedMotion
        ? 'reduce'
        : fallback.motionPreference;
  const vmPhase = asVmPhase(raw.vm_phase, fallback.vm.phase);

  const rawPresence = isRecord(raw.presence) ? raw.presence : null;
  const presence: PresencePrefs = rawPresence
    ? {
        launchAtLogin: asBoolean(rawPresence.launch_at_login, fallback.presence.launchAtLogin),
        trayModeOnly: asBoolean(rawPresence.tray_only, fallback.presence.trayModeOnly),
        keepRunningInTray: asBoolean(rawPresence.keep_awake, fallback.presence.keepRunningInTray),
        autoStartVm: asBoolean(
          rawPresence.auto_start_vm ?? rawPresence.autoStartVm,
          fallback.presence.autoStartVm ?? true,
        ),
      }
    : fallback.presence;

  const rawOobe = isRecord(raw.oobe) ? raw.oobe : null;
  const oobe: OobeStatusState = rawOobe
    ? {
        showOnLaunch: asBoolean(rawOobe.show_on_launch ?? rawOobe.showOnLaunch, false),
        completed: asBoolean(rawOobe.completed, false),
        skipped: asBoolean(rawOobe.skipped, false),
      }
    : fallback.oobe;

  const rawVmObj = isRecord(raw.vm) ? raw.vm : null;
  const rawVmRes = isRecord(raw.vm_resources) ? raw.vm_resources : null;
  const rawViewport = isRecord(raw.desktop_viewport) ? raw.desktop_viewport : null;
  const rawVmStats = isRecord(raw.vm_stats) ? raw.vm_stats : null;
  const rawPreReset = rawVmRes?.pre_reset_copies ?? raw.pre_reset_copies;

  const nowSec = Math.floor(Date.now() / 1000);
  const preResetSnapshots = Array.isArray(rawPreReset)
    ? rawPreReset.filter(isRecord).map((item) => {
        const createdUnix = asNumber(item.created_unix_secs ?? item.created_at_unix, 0);
        const createdIso =
          asString(item.created_at_iso ?? item.createdIso, '') ||
          (createdUnix > 0 ? new Date(createdUnix * 1000).toISOString() : '');
        const expiresUnix = asNumber(item.expires_unix_secs ?? item.expires_at_unix, 0);
        const expiresInHours =
          expiresUnix > 0 ? Math.max(0, Math.ceil((expiresUnix - nowSec) / 3600)) : 0;
        return {
          slotId: asString(item.file_name ?? item.slotId),
          label: asString(item.file_name ?? item.label),
          createdIso,
          expiresInHours,
          sizeBytes: asNumber(item.size_bytes ?? item.sizeBytes, 0),
        };
      })
    : fallback.vm.preResetSnapshots;

  const vmProcesses: readonly VmProcessInfo[] =
    rawVmStats && Array.isArray(rawVmStats.processes)
      ? rawVmStats.processes.filter(isRecord).map((p) => ({
          pid: asNumber(p.pid, 0),
          command: asString(p.name ?? p.command),
          cpuPercent: asNumber(p.cpu_pct_x10, 0) / 10,
          rssMb: asNumber(p.rss_mb ?? p.rssMb, 0),
          cgroup: asBoolean(p.is_service, false) ? 'system.service' : 'dictator-liberated-session',
        }))
      : fallback.vm.processes;

  const sharedFolders: readonly VmSharedFolder[] =
    rawVmRes && Array.isArray(rawVmRes.shared_folders)
      ? rawVmRes.shared_folders.filter(isRecord).map((f) => ({
          id: asString(f.id),
          name: asString(f.name),
          hostPath: asString(f.hostPath ?? f.host_path),
          guestPath: asString(f.guestPath ?? f.guest_path),
          readOnly: asBoolean(f.readOnly ?? f.read_only, false),
          mounted: asBoolean(f.mounted, false),
          pendingRestart: asBoolean(f.pendingRestart ?? f.pending_restart, false),
        }))
      : (fallback.vm.sharedFolders ?? []);

  const sharedFoldersPendingRestart = rawVmRes
    ? asBoolean(
        rawVmRes.shared_folders_pending_restart ?? rawVmRes.sharedFoldersPendingRestart,
        fallback.vm.sharedFoldersPendingRestart ?? false,
      )
    : (fallback.vm.sharedFoldersPendingRestart ?? false);

  const vm: VmStats = {
    ...fallback.vm,
    phase: vmPhase,
    uptimeSeconds: rawVmStats ? asNumber(rawVmStats.uptime_secs, fallback.vm.uptimeSeconds) : fallback.vm.uptimeSeconds,
    cpuCores: rawVmRes ? asNumber(rawVmRes.cpus, fallback.vm.cpuCores) : fallback.vm.cpuCores,
    cpuLoadPercent: rawVmStats ? asNumber(rawVmStats.cpu_load_pct, fallback.vm.cpuLoadPercent) : fallback.vm.cpuLoadPercent,
    ramMb: rawVmRes ? asNumber(rawVmRes.ram_mb, fallback.vm.ramMb) : fallback.vm.ramMb,
    ramUsedMb: rawVmStats ? asNumber(rawVmStats.ram_used_mb, fallback.vm.ramUsedMb) : fallback.vm.ramUsedMb,
    diskGb: rawVmRes ? asNumber(rawVmRes.disk_gb, fallback.vm.diskGb) : fallback.vm.diskGb,
    diskUsedGb: rawVmStats ? asNumber(rawVmStats.disk_used_gb, fallback.vm.diskUsedGb) : fallback.vm.diskUsedGb,
    processes: vmProcesses,
    preResetSnapshots,
    sharedFolders,
    sharedFoldersPendingRestart,
    consoleLines: Array.isArray(raw.vm_console_lines)
      ? raw.vm_console_lines.filter((x): x is string => typeof x === 'string')
      : fallback.vm.consoleLines,
    bootStageLabel:
      typeof raw.vm_boot_label === 'string' && raw.vm_boot_label.trim().length > 0
        ? raw.vm_boot_label
        : null,
    bootProgressPercent:
      typeof raw.vm_boot_percent === 'number' && Number.isFinite(raw.vm_boot_percent)
        ? raw.vm_boot_percent
        : null,
    activityLines: Array.isArray(raw.activity_lines)
      ? raw.activity_lines.filter((x): x is string => typeof x === 'string')
      : fallback.vm.activityLines,
    storage: {
      ...fallback.vm.storage,
      locationKind: rawVmRes?.external_storage_path ? 'external' : 'local',
      path: asString(
        rawVmRes?.external_storage_path ?? rawVmRes?.storage_path,
        fallback.vm.storage.path,
      ),
      freeBytes: asNumber(
        rawVmObj?.host_free_bytes ??
          rawVmObj?.hostFreeBytes ??
          rawVmRes?.host_free_bytes ??
          rawVmRes?.free_bytes ??
          rawVmStats?.host_free_bytes ??
          raw.host_free_bytes,
        fallback.vm.storage.freeBytes,
      ),
    },
    desktopInstalled: (() => {
      const rawPluginsObj = isRecord(raw.plugins) ? raw.plugins : null;
      const rawVmPlugins =
        rawPluginsObj && Array.isArray(rawPluginsObj.vm_plugins)
          ? rawPluginsObj.vm_plugins.filter(isRecord)
          : null;
      const rawDesktopPlugin = rawVmPlugins?.find((p) => asString(p.slug) === 'desktop');
      if (rawDesktopPlugin) {
        const hasErr =
          typeof rawDesktopPlugin.last_error === 'string' &&
          rawDesktopPlugin.last_error.trim().length > 0;
        return asBoolean(rawDesktopPlugin.installed, false) && !hasErr;
      }
      return rawViewport
        ? asBoolean(rawViewport.desktop_addon_installed, fallback.vm.desktopInstalled)
        : fallback.vm.desktopInstalled;
    })(),
    desktopTakeoverActive: rawViewport
      ? asBoolean(rawViewport.takeover_active, fallback.vm.desktopTakeoverActive)
      : fallback.vm.desktopTakeoverActive,
    desktopDetachedOpen: rawViewport
      ? asBoolean(rawViewport.detached_open, fallback.vm.desktopDetachedOpen)
      : fallback.vm.desktopDetachedOpen,
    desktopWsBridgeUrl: asString(rawViewport?.ws_bridge_url, '') || null,
  };

  const rawBot = isRecord(raw.bot_status) ? raw.bot_status : null;
  const botPaired = rawBot ? asBoolean(rawBot.paired, false) : false;
  const fallbackBotAvatar =
    (fallback.botFather as unknown as { readonly botAvatarDataUrl?: string | null }).botAvatarDataUrl ?? null;
  const botAvatarExtras = rawBot
    ? {
        botAvatarDataUrl:
          typeof rawBot.bot_avatar_data_url === 'string'
            ? rawBot.bot_avatar_data_url
            : typeof rawBot.botAvatarDataUrl === 'string'
              ? rawBot.botAvatarDataUrl
              : rawBot.bot_avatar_data_url === null || rawBot.botAvatarDataUrl === null
                ? null
                : fallbackBotAvatar,
      }
    : { botAvatarDataUrl: fallbackBotAvatar };
  const botFather: BotFatherStatus = rawBot
    ? {
        ...fallback.botFather,
        enabled: asBoolean(rawBot.enabled, fallback.botFather.enabled),
        tokenConfigured: asBoolean(rawBot.token_present, fallback.botFather.tokenConfigured),
        pollingState: mapBotPollingState(rawBot.polling_phase ?? rawBot.polling_state, fallback.botFather.pollingState),
        maskedTokenPreview:
          typeof rawBot.masked_token === 'string'
            ? rawBot.masked_token
            : rawBot.masked_token === null
              ? null
              : fallback.botFather.maskedTokenPreview,
        pairingSeal: mapPairingSeal(botPaired, rawBot.pairing_state),
        pairedOwnerChatId:
          typeof rawBot.paired_owner_chat_id === 'number'
            ? rawBot.paired_owner_chat_id
            : rawBot.paired_owner_chat_id === null
              ? null
              : fallback.botFather.pairedOwnerChatId,
        botUsername:
          typeof rawBot.bot_username === 'string'
            ? rawBot.bot_username
            : rawBot.bot_username === null
              ? null
              : fallback.botFather.botUsername,
        pairingCode:
          typeof rawBot.active_pairing_code === 'string'
            ? rawBot.active_pairing_code
            : rawBot.active_pairing_code === null
              ? null
              : fallback.botFather.pairingCode,
        pairingCodeExpiresInSec:
          typeof rawBot.pairing_expires_in_secs === 'number'
            ? rawBot.pairing_expires_in_secs
            : rawBot.pairing_expires_in_secs === null
              ? null
              : fallback.botFather.pairingCodeExpiresInSec,
        pairingFingerprint:
          typeof rawBot.pairing_seal === 'string'
            ? rawBot.pairing_seal
            : fallback.botFather.pairingFingerprint,
        conflict409Count3h: asNumber(rawBot.conflict_409_count_3h, fallback.botFather.conflict409Count3h),
        canReadAllGroupMessages:
          typeof rawBot.can_read_all_group_messages === 'boolean'
            ? rawBot.can_read_all_group_messages
            : typeof rawBot.canReadAllGroupMessages === 'boolean'
              ? rawBot.canReadAllGroupMessages
              : rawBot.can_read_all_group_messages === null || rawBot.canReadAllGroupMessages === null
                ? null
                : (fallback.botFather.canReadAllGroupMessages ?? null),
        lastError:
          typeof rawBot.last_error === 'string'
            ? rawBot.last_error
            : rawBot.last_error === null
              ? null
              : fallback.botFather.lastError,
        ...botAvatarExtras,
      }
    : fallback.botFather;

  const rawMtproto = isRecord(raw.mtproto) ? raw.mtproto : null;
  const fallbackMtprotoExt = fallback.mtproto as unknown as {
    readonly displayName?: string | null;
    readonly avatarDataUrl?: string | null;
  };
  const mtproto: MtprotoAccountStatus = rawMtproto
    ? {
        ...fallback.mtproto,
        ...(rawMtproto as unknown as Partial<MtprotoAccountStatus>),
        authStep: normalizeMtprotoAuthStep(
          rawMtproto.authStep ?? rawMtproto.auth_step,
          fallback.mtproto.authStep,
        ),
        ...{
          displayName:
            typeof rawMtproto.displayName === 'string'
              ? rawMtproto.displayName
              : typeof rawMtproto.display_name === 'string'
                ? rawMtproto.display_name
                : rawMtproto.displayName === null || rawMtproto.display_name === null
                  ? null
                  : fallbackMtprotoExt.displayName ?? null,
          avatarDataUrl:
            typeof rawMtproto.avatarDataUrl === 'string'
              ? rawMtproto.avatarDataUrl
              : typeof rawMtproto.avatar_data_url === 'string'
                ? rawMtproto.avatar_data_url
                : rawMtproto.avatarDataUrl === null || rawMtproto.avatar_data_url === null
                  ? null
                  : fallbackMtprotoExt.avatarDataUrl ?? null,
          aiToolsEnabled:
            typeof rawMtproto.aiToolsEnabled === 'boolean'
              ? rawMtproto.aiToolsEnabled
              : typeof rawMtproto.ai_tools_enabled === 'boolean'
                ? rawMtproto.ai_tools_enabled
                : fallback.mtproto.aiToolsEnabled ?? true,
        },
      }
    : fallback.mtproto;

  const rawModelsCfg = isRecord(raw.models_config) ? raw.models_config : null;
  const rawLatestEval = isRecord(raw.latest_eval) ? raw.latest_eval : null;
  const evalCases =
    rawLatestEval && Array.isArray(rawLatestEval.cases) ? rawLatestEval.cases.filter(isRecord) : null;
  const failedFromCases = evalCases
    ? evalCases
        .filter((c) => !asBoolean(c.passed, true))
        .map((c) => asString(c.case_id ?? c.id))
        .filter(Boolean)
    : null;
  const latestEval: EvalSuiteSummary | null = rawLatestEval
    ? {
        suiteName: asString(rawLatestEval.suite, 'default'),
        passed: asNumber(rawLatestEval.passed_count ?? rawLatestEval.passed, 0),
        total: asNumber(rawLatestEval.total_count ?? rawLatestEval.total, 0),
        medianLatencyMs: asNumber(rawLatestEval.median_latency_ms, 0),
        timestampIso: asString(rawLatestEval.started_at ?? rawLatestEval.timestamp_iso),
        failedCases: failedFromCases
          ? failedFromCases
          : Array.isArray(rawLatestEval.failed_cases)
            ? rawLatestEval.failed_cases.filter((x): x is string => typeof x === 'string')
            : [],
        passToFailRegressions: asNumber(rawLatestEval.pass_to_fail_regressions, 0),
        latencyRegressions: asNumber(rawLatestEval.latency_regressions, 0),
        httpTtfbMs: asNumber(rawLatestEval.http_ttfb_ms, 0),
        wsPooledTtfbMs: asNumber(rawLatestEval.ws_pooled_ttfb_ms, 0),
      }
    : null;

  const accounts = Array.isArray(raw.providers)
    ? normalizeProviderAccounts(raw.providers)
    : fallback.models.accounts;
  const providerConfigured = asBoolean(raw.provider_configured, false);
  const hasConnectedAccount = accounts.some((a) => a.connected || a.active);
  const activeProviderId =
    !providerConfigured && !hasConnectedAccount
      ? null
      : typeof raw.active_provider === 'string' && raw.active_provider.length > 0
        ? raw.active_provider
        : accounts.find((a) => a.active)?.id ??
          (providerConfigured ? fallback.models.activeProviderId : null);

  const rawModelsFetchError =
    rawModelsCfg && rawModelsCfg.models_fetch_error !== undefined
      ? typeof rawModelsCfg.models_fetch_error === 'string'
        ? rawModelsCfg.models_fetch_error
        : null
      : fallback.models.modelsFetchError;
  const modelsFetchError =
    activeProviderId === null && !hasConnectedAccount ? null : rawModelsFetchError;

  const models: ModelConfigState = {
    ...fallback.models,
    activeProviderId,
    primaryModelId:
      typeof rawModelsCfg?.primary_model === 'string'
        ? rawModelsCfg.primary_model
        : typeof raw.active_model === 'string'
          ? raw.active_model
          : fallback.models.primaryModelId,
    fastLaneModelId:
      typeof rawModelsCfg?.fast_lane_model === 'string'
        ? rawModelsCfg.fast_lane_model
        : rawModelsCfg?.fast_lane_model === null
          ? null
          : (fallback.models.fastLaneModelId ?? null),
    autoFastLaneRouting: rawModelsCfg
      ? asBoolean(rawModelsCfg.auto_speed_routing, fallback.models.autoFastLaneRouting ?? true)
      : (fallback.models.autoFastLaneRouting ?? true),
    reasoningEffort:
      asReasoningEffort(rawModelsCfg?.reasoning_effort) ?? fallback.models.reasoningEffort,
    priorityProcessingSpeed: rawModelsCfg
      ? asString(rawModelsCfg.service_tier, '').toLowerCase() === 'priority'
      : (fallback.models.priorityProcessingSpeed ?? false),
    vmInternetEnabled: rawModelsCfg
      ? asBoolean(rawModelsCfg.vm_internet, fallback.models.vmInternetEnabled)
      : fallback.models.vmInternetEnabled,
    autoApproveVmCommands: rawModelsCfg
      ? asBoolean(rawModelsCfg.vm_auto_approve, fallback.models.autoApproveVmCommands)
      : fallback.models.autoApproveVmCommands,
    backgroundReportReview: rawModelsCfg
      ? asBoolean(rawModelsCfg.background_report_review, fallback.models.backgroundReportReview)
      : fallback.models.backgroundReportReview,
    dailyRequestsUsed: asNumber(raw.daily_requests_used, fallback.models.dailyRequestsUsed),
    dailyQuotaLimit: rawModelsCfg
      ? asNumber(rawModelsCfg.daily_request_limit, fallback.models.dailyQuotaLimit)
      : asNumber(raw.daily_request_limit, fallback.models.dailyQuotaLimit),
    autoCompactTokens: rawModelsCfg && typeof rawModelsCfg.auto_compact_tokens === 'number'
      ? rawModelsCfg.auto_compact_tokens
      : (fallback.models.autoCompactTokens ?? 250_000),
    oauthPending: rawModelsCfg
      ? asBoolean(rawModelsCfg.oauth_pending, fallback.models.oauthPending)
      : fallback.models.oauthPending,
    oauthUrl: typeof rawModelsCfg?.oauth_url === 'string' ? rawModelsCfg.oauth_url : fallback.models.oauthUrl,
    accounts,
    availableModels: rawModelsCfg && Array.isArray(rawModelsCfg.available_models)
      ? normalizeModelDescriptors(rawModelsCfg.available_models)
      : fallback.models.availableModels,
    modelsFetchError,
    lastProbeResult:
      rawModelsCfg && isRecord(rawModelsCfg.last_probe_result)
        ? {
            ok: asBoolean(rawModelsCfg.last_probe_result.ok, false),
            providerId: asString(rawModelsCfg.last_probe_result.provider_id),
            model: asString(rawModelsCfg.last_probe_result.model),
            latencyMs: asNumber(rawModelsCfg.last_probe_result.latency_ms, 0),
            message: asString(rawModelsCfg.last_probe_result.message),
          }
        : fallback.models.lastProbeResult,
    latestEval,
  };

  const rawUpdates = isRecord(raw.updates)
    ? raw.updates
    : isRecord(raw.update_status)
      ? raw.update_status
      : null;
  const updates: UpdatesDiagnosticsState = (() => {
    if (!rawUpdates) return fallback.updates;

    let stateAvailableVersion: string | null = null;
    let stateAvailableBuild: number | null = null;
    let verifyingSignatures = false;
    let stagedReadyToRestart = false;
    let stateDownloadProgress: number | null = null;
    let stateError: string | null = null;

    const rawUpdateState = rawUpdates.app_update_state;
    if (isRecord(rawUpdateState)) {
      if (isRecord(rawUpdateState.Available)) {
        stateAvailableVersion = asString(rawUpdateState.Available.version, '') || null;
        const b = asNumber(rawUpdateState.Available.build_number, 0);
        stateAvailableBuild = b > 0 ? b : null;
      } else if (isRecord(rawUpdateState.Verifying)) {
        verifyingSignatures = true;
        const b = asNumber(rawUpdateState.Verifying.build_number, 0);
        stateAvailableBuild = b > 0 ? b : null;
      } else if (isRecord(rawUpdateState.Ready)) {
        stagedReadyToRestart = true;
        if (isRecord(rawUpdateState.Ready.item)) {
          stateAvailableVersion = asString(rawUpdateState.Ready.item.version, '') || null;
          const b = asNumber(rawUpdateState.Ready.item.build_number, 0);
          stateAvailableBuild = b > 0 ? b : null;
        }
      } else if (isRecord(rawUpdateState.Installing)) {
        stateDownloadProgress = 90;
        const b = asNumber(rawUpdateState.Installing.build_number, 0);
        stateAvailableBuild = b > 0 ? b : null;
      } else if (isRecord(rawUpdateState.Failed)) {
        stateError = asString(rawUpdateState.Failed.reason, '') || null;
        const b = asNumber(rawUpdateState.Failed.blocked_build, 0);
        stateAvailableBuild = b > 0 ? b : null;
      }
    }

    const topAvailableVersion =
      typeof rawUpdates.available_version === 'string' && rawUpdates.available_version.trim()
        ? rawUpdates.available_version.trim()
        : null;
    const topDownloadProgress =
      typeof rawUpdates.download_progress_percent === 'number' &&
      Number.isFinite(rawUpdates.download_progress_percent)
        ? rawUpdates.download_progress_percent
        : null;
    const topLastError =
      typeof rawUpdates.last_error === 'string' && rawUpdates.last_error.trim()
        ? rawUpdates.last_error.trim()
        : null;

    return {
      ...fallback.updates,
      appVersion: asString(rawUpdates.app_version, fallback.updates.appVersion),
      appBuild: asNumber(rawUpdates.build_number, fallback.updates.appBuild),
      gitCommit: asString(rawUpdates.git_commit, fallback.updates.gitCommit),
      buildDate: asString(rawUpdates.build_date, fallback.updates.buildDate),
      hostOsLabel: asString(rawUpdates.host_os_label, ''),
      appUpdateAvailable: topAvailableVersion ?? stateAvailableVersion,
      appUpdateBuild: stateAvailableBuild,
      downloadProgressPercent: topDownloadProgress ?? stateDownloadProgress,
      verifyingSignatures,
      stagedReadyToRestart,
      autoInstallAppUpdates: asBoolean(
        rawUpdates.auto_install_app_updates,
        fallback.updates.autoInstallAppUpdates,
      ),
      nightlyAutoAgentUpdate: asBoolean(
        rawUpdates.auto_agent_update,
        fallback.updates.nightlyAutoAgentUpdate,
      ),
      agentVersion: asString(rawUpdates.agent_installed_version, fallback.updates.agentVersion),
      agentUpdateAvailable:
        typeof rawUpdates.agent_available_version === 'string'
          ? rawUpdates.agent_available_version
          : null,
      lastCheckedLabel: asString(rawUpdates.last_checked_iso, fallback.updates.lastCheckedLabel),
      releaseNotes:
        typeof rawUpdates.release_notes === 'string' ? rawUpdates.release_notes : null,
      releaseUrl:
        typeof rawUpdates.release_url === 'string' ? rawUpdates.release_url : null,
      installStrategy: mapInstallStrategyFromRust(rawUpdates.install_strategy),
      assetName:
        typeof rawUpdates.asset_name === 'string' ? rawUpdates.asset_name : null,
      updateError: topLastError ?? stateError,
    };
  })();

  const rawPolicySnap = isRecord(raw.telegram_policy) ? raw.telegram_policy : null;
  const rawPolicyInner = rawPolicySnap && isRecord(rawPolicySnap.policy) ? rawPolicySnap.policy : rawPolicySnap;
  const perAction = isRecord(rawPolicyInner?.per_action_rules) ? rawPolicyInner.per_action_rules : null;
  const telegramPolicy: TelegramPermissionsPolicy = rawPolicyInner
    ? {
        ...fallback.telegramPolicy,
        agentInMessagingEnabled: asBoolean(rawPolicyInner.enabled, fallback.telegramPolicy.agentInMessagingEnabled),
        fullAccessEnabled: asBoolean(rawPolicyInner.full_access, fallback.telegramPolicy.fullAccessEnabled),
        maxMessagesPerRead: asNumber(rawPolicyInner.max_messages_per_read, fallback.telegramPolicy.maxMessagesPerRead),
        readSearchRule: perAction ? mapRuleDecision(perAction.read_messages, fallback.telegramPolicy.readSearchRule) : fallback.telegramPolicy.readSearchRule,
        sendMessageFileRule: perAction ? mapRuleDecision(perAction.send_message, fallback.telegramPolicy.sendMessageFileRule) : fallback.telegramPolicy.sendMessageFileRule,
        savedMessagesRule: mapRuleDecision(rawPolicyInner.saved_messages_rule, fallback.telegramPolicy.savedMessagesRule),
        blockedChatIds: Array.isArray(rawPolicyInner.blocked_chats)
          ? rawPolicyInner.blocked_chats.filter((x): x is string => typeof x === 'string')
          : fallback.telegramPolicy.blockedChatIds,
        alwaysAllowedRules: Array.isArray(rawPolicyInner.always_allow_rules)
          ? rawPolicyInner.always_allow_rules.filter(isRecord).map((rule, idx) => ({
              id: asString(rule.id ?? rule.action, `aa-${idx}`),
              action: asString(rule.action),
              targetLabel:
                asString(rule.title, '').trim() ||
                asString(rule.target_label ?? rule.target ?? rule.chat_id, 'Any chat'),
              chatId:
                typeof rule.chat_id === 'string' && rule.chat_id.trim()
                  ? rule.chat_id.trim()
                  : undefined,
              grantedIso: asString(rule.granted_at_iso ?? rule.granted_iso),
            }))
          : fallback.telegramPolicy.alwaysAllowedRules,
        autoResponder: (() => {
          const rawAr = rawPolicyInner.auto_responder ?? rawPolicyInner.autoResponder;
          if (!isRecord(rawAr)) {
            return fallback.telegramPolicy.autoResponder ?? { enabled: false, contacts: [] };
          }
          const rawContacts = Array.isArray(rawAr.contacts) ? rawAr.contacts : [];
          return {
            enabled: asBoolean(rawAr.enabled, false),
            contacts: rawContacts.filter(isRecord).map((c) => {
              const p = isRecord(c.permissions) ? c.permissions : {};
              const rawAv = asString(c.avatarDataUrl ?? c.avatar_data_url, '').trim();
              const rawUname = asString(c.username, '').trim();
              const rawCustom = asString(c.customInstructions ?? c.custom_instructions, '').trim();
              return {
                userId: asNumber(c.userId ?? c.user_id, 0),
                displayName: asString(c.displayName ?? c.display_name, 'Contact'),
                ...(rawUname ? { username: rawUname } : {}),
                ...(rawAv.startsWith('data:image/') ? { avatarDataUrl: rawAv } : {}),
                enabled: asBoolean(c.enabled, true),
                permissions: {
                  allowReply: asBoolean(p.allowReply ?? p.allow_reply, true),
                  allowSendFiles: asBoolean(p.allowSendFiles ?? p.allow_send_files, false),
                  allowCreateNotes: asBoolean(p.allowCreateNotes ?? p.allow_create_notes, true),
                  allowReadThisChat: asBoolean(p.allowReadThisChat ?? p.allow_read_this_chat, false),
                  allowWebSearch: asBoolean(p.allowWebSearch ?? p.allow_web_search, false),
                  allowCodeExecution: asBoolean(p.allowCodeExecution ?? p.allow_code_execution, false),
                  allowBrowser: asBoolean(p.allowBrowser ?? p.allow_browser, false),
                  allowMediaTools: asBoolean(p.allowMediaTools ?? p.allow_media_tools, false),
                  allowHostNotifications: asBoolean(p.allowHostNotifications ?? p.allow_host_notifications, false),
                  allowReadCalendar: asBoolean(p.allowReadCalendar ?? p.allow_read_calendar, false),
                  allowMemoryRead: asBoolean(p.allowMemoryRead ?? p.allow_memory_read, false),
                },
                ...(rawCustom ? { customInstructions: rawCustom } : {}),
              };
            }).filter((c) => c.userId !== 0),
          };
        })(),
        tamperDiff:
          typeof rawPolicySnap?.tampered_notice === 'string' && rawPolicySnap.tampered_notice.length > 0
            ? {
                detected: true,
                timestampIso: new Date().toISOString(),
                reason: rawPolicySnap.tampered_notice,
                quarantinedBackupPath: 'telegram_policy.json.rejected',
                diffLines: [rawPolicySnap.tampered_notice],
              }
            : null,
      }
    : { ...fallback.telegramPolicy };

  const telegramActivity: readonly TelegramActivityEntry[] = Array.isArray(raw.telegram_activity_log)
    ? raw.telegram_activity_log.filter(isRecord).map((entry) => ({
        id: asString(entry.id),
        timestampIso: asString(entry.timestamp_iso),
        calendarDay: asString(entry.day_group),
        action: asString(entry.action),
        target: asString(entry.chat_label),
        origin: (asString(entry.origin, 'agent') as TelegramActivityEntry['origin']),
        outcome: (asString(entry.outcome, 'allowed') as TelegramActivityEntry['outcome']),
        detail: asString(entry.detail),
      }))
    : fallback.telegramActivity;

  const rawHost = isRecord(raw.host_desktop) ? raw.host_desktop : null;
  const rawScriptRules = rawHost && isRecord(rawHost.script_rules) ? rawHost.script_rules : null;
  const hostDesktop: HostDesktopState = rawHost
    ? (() => {
        const scriptsMasterEnabled = asBoolean(
          rawHost.scripts_enabled,
          fallback.hostDesktop.scriptsMasterEnabled,
        );
        const contactsCalendarsSupported =
          asBoolean(rawHost.contacts_supported, false) ||
          asBoolean(rawHost.calendars_supported, false);
        const notesRemindersSupported =
          asBoolean(rawHost.notes_supported, false) ||
          asBoolean(rawHost.reminders_supported, false);
        const ideBridgeSupported = asBoolean(rawHost.ide_bridge_supported, false);
        const adapters: readonly OptionalAdapterStatus[] = [
          {
            id: 'contacts-calendars',
            label: 'Contacts & Calendars',
            description: 'Optional OS contacts and calendar adapter',
            requiredInCore: false,
            availableOnPlatform: contactsCalendarsSupported,
            connected: contactsCalendarsSupported && scriptsMasterEnabled,
          },
          {
            id: 'os-notes-reminders',
            label: 'OS Notes & Reminders',
            description: 'Optional OS notes and reminders adapter',
            requiredInCore: false,
            availableOnPlatform: notesRemindersSupported,
            connected: notesRemindersSupported && scriptsMasterEnabled,
          },
          {
            id: 'ide-workspace-bridge',
            label: 'IDE Workspace Bridge',
            description: 'Optional host IDE workspace bridge adapter',
            requiredInCore: false,
            availableOnPlatform: ideBridgeSupported,
            connected: ideBridgeSupported && scriptsMasterEnabled,
          },
        ];
        return {
          ...fallback.hostDesktop,
          accessibilityGranted: asBoolean(
            rawHost.accessibility_granted,
            fallback.hostDesktop.accessibilityGranted,
          ),
          scriptsMasterEnabled,
          vaultSaveError: rawHost.vault_save_error ? asString(rawHost.vault_save_error) : null,
          scripts: fallback.hostDesktop.scripts.map((s) => ({
            ...s,
            decision: rawScriptRules ? mapRuleDecision(rawScriptRules[s.id], s.decision) : s.decision,
          })),
          rememberedAnswers: Array.isArray(rawHost.remembered_answers)
            ? rawHost.remembered_answers.filter(isRecord).map((r) => ({
                id: asString(r.id),
                decision: asString(r.decision, '').toLowerCase().includes('never')
                  ? ('never-allow' as const)
                  : ('always-allow' as const),
                actionTitle: asString(r.scope),
                scopeLabel: asString(r.scope),
                targetLabel: asString(r.target_label) || undefined,
                savedIso: asString(r.created_at_iso),
              }))
            : fallback.hostDesktop.rememberedAnswers,
          adapters,
        };
      })()
    : fallback.hostDesktop;

  const pendingRequests: readonly PendingSecretRequest[] = Array.isArray(raw.pending_secret_requests)
    ? raw.pending_secret_requests.filter(isRecord).map((req) => {
        const parsedMs = Date.parse(asString(req.requested_at_iso, ''));
        const requestedSecondsAgo = Number.isFinite(parsedMs)
          ? Math.max(0, Math.floor((Date.now() - parsedMs) / 1000))
          : 0;
        return {
          id: asString(req.id),
          secretName: asString(req.name),
          reason: asString(req.reason),
          requestedSecondsAgo,
          timeoutSeconds: asNumber(req.timeout_seconds, 180),
        };
      })
    : fallback.secrets.pendingRequests;

  const storedSecrets: readonly StoredSecretSlot[] = Array.isArray(raw.stored_secrets)
    ? raw.stored_secrets.filter(isRecord).map((s) => ({
        name: asString(s.name),
        maskedPreview: '••••••••',
        exportToVm: asBoolean(s.export_to_vm, false),
        updatedIso: asString(s.updated_at_iso),
      }))
    : fallback.secrets.storedSecrets;

  const secrets: SecretsVaultState = {
    ...fallback.secrets,
    pendingRequests,
    storedSecrets,
  };

  const rawPlugins = isRecord(raw.plugins) ? raw.plugins : null;
  const vmAddons: readonly VmAddonItem[] =
    rawPlugins && Array.isArray(rawPlugins.vm_plugins)
      ? rawPlugins.vm_plugins.filter(isRecord).map((p) => {
          const slug = asString(p.slug);
          const lastError =
            typeof p.last_error === 'string' && p.last_error.trim().length > 0
              ? p.last_error.trim()
              : null;
          const rawInstalled = asBoolean(p.installed, false);
          return {
            id: slug,
            name: asString(p.title),
            sizeLabel: `${asNumber(p.estimated_mb, 0)} MB`,
            installed: rawInstalled && !lastError,
            required: asBoolean(
              p.required ?? p.is_default,
              slug === 'toolbox' || slug === 'deep-memory',
            ),
            failureAttempts: asNumber(p.failure_attempts, lastError ? 1 : 0),
            backoffNote: lastError,
            outdatedBaseImage: false,
          };
        })
      : fallback.plugins.vmAddons;

  const hostMcpServers: readonly HostMcpServer[] =
    rawPlugins && Array.isArray(rawPlugins.mcp_servers)
      ? rawPlugins.mcp_servers.filter(isRecord).map((srv) => {
          const toolRulesObj = isRecord(srv.tool_rules) ? srv.tool_rules : {};
          const rules = Object.entries(toolRulesObj).map(([toolName, decision]) => ({
            id: toolName,
            label: toolName,
            kind: 'interact' as const,
            decision: mapRuleDecision(decision),
          }));
          const rawUrl = typeof srv.url === 'string' && srv.url.trim().length > 0 ? srv.url.trim() : undefined;
          const rawCmd = asString(srv.command);
          const rawTransport = asString(srv.transport).toLowerCase();
          const transport: 'stdio' | 'streamable-http' =
            rawTransport === 'streamable-http' ||
            rawTransport === 'http' ||
            rawTransport === 'sse' ||
            Boolean(rawUrl) ||
            rawCmd.startsWith('http://') ||
            rawCmd.startsWith('https://')
              ? 'streamable-http'
              : 'stdio';
          return {
            id: asString(srv.id),
            name: asString(srv.id),
            preset: false,
            optionalAdapter: false,
            availableOnPlatform: true,
            connected: true,
            transport,
            advertisedToolsCount: rules.length,
            lastError: null,
            rules,
            url: rawUrl,
            command: rawCmd || undefined,
            hasAuthToken: asBoolean(srv.has_auth_token, false),
            envKeys: Array.isArray(srv.env_keys)
              ? srv.env_keys.filter((k): k is string => typeof k === 'string')
              : [],
            headerKeys: Array.isArray(srv.header_keys)
              ? srv.header_keys.filter((k): k is string => typeof k === 'string')
              : [],
          };
        })
      : fallback.plugins.hostMcpServers;

  const STAGE_INDEX_BY_NAME: Record<string, number> = {
    waiting: 1,
    stopping: 2,
    preparing: 3,
    booting: 4,
    network: 5,
    installing: 6,
    environment: 7,
    pip: 8,
    model: 9,
    service: 10,
    restarting: 11,
    done: 14,
    failed: 14,
    cancelled: 14,
  };

  const installingPlugin =
    rawPlugins && Array.isArray(rawPlugins.vm_plugins)
      ? rawPlugins.vm_plugins.filter(isRecord).find((p) => Boolean(p.installing_stage))
      : null;

  const activeInstall = (() => {
    if (!installingPlugin) return null;
    const slug = asString(installingPlugin.slug);
    const prevActive =
      fallback.plugins.activeInstall?.addonId === slug ? fallback.plugins.activeInstall : null;
    const rawStage = asString(installingPlugin.installing_stage);
    const mappedStageIndex = STAGE_INDEX_BY_NAME[rawStage.toLowerCase()] ?? 1;
    return {
      addonId: slug,
      addonName: asString(installingPlugin.title || prevActive?.addonName || slug),
      sizeLabel: `${asNumber(installingPlugin.estimated_mb, 0)} MB`,
      stageIndex: prevActive ? Math.max(prevActive.stageIndex, mappedStageIndex) : mappedStageIndex,
      stageTotal: 14 as const,
      stageName: prevActive?.stageName || rawStage,
      progressPercent: prevActive ? prevActive.progressPercent : 5,
      elapsedSeconds: prevActive ? prevActive.elapsedSeconds : 0,
      logLines: prevActive ? prevActive.logLines : [],
    };
  })();

  const plugins: PluginsState = {
    ...fallback.plugins,
    vmAddons,
    hostMcpServers,
    activeInstall,
  };

  const rawMem = isRecord(raw.memory) ? raw.memory : null;
  const savedMemories: readonly SavedMemoryItem[] =
    rawMem && Array.isArray(rawMem.items)
      ? rawMem.items.filter(isRecord).map((item, idx) => ({
          id:
            typeof item.id === 'number'
              ? String(item.id)
              : asString(item.id, '') || `mem-${idx + 1}`,
          kind: mapMemoryKindFromRust(item.kind),
          content: asString(item.text ?? item.content),
          source: asString(item.source, 'Saved'),
          ageLabel: formatRelativeMemoryAge(
            item.created_at ?? item.created_at_iso ?? item.ageLabel,
          ),
          uses: asNumber(item.use_count ?? item.uses, 0),
        }))
      : fallback.memory.savedMemories;

  const lastReflectionIso =
    rawMem && typeof rawMem.last_reflection_iso === 'string' && rawMem.last_reflection_iso.trim()
      ? rawMem.last_reflection_iso.trim()
      : null;

  const memory: MemoryState = rawMem
    ? {
        ...fallback.memory,
        deepMemoryEnabled: asBoolean(rawMem.deep_memory_enabled, fallback.memory.deepMemoryEnabled),
        learnFromMessagingUsage: asBoolean(rawMem.learn_from_usage, fallback.memory.learnFromMessagingUsage),
        usageEvents30dCount: asNumber(rawMem.usage_events_30d, fallback.memory.usageEvents30dCount),
        lastDailyReflectionLabel: lastReflectionIso
          ? formatRelativeMemoryAge(lastReflectionIso)
          : fallback.memory.lastDailyReflectionLabel,
        lastReflectionIso,
        clearGeneration: asNumber(rawMem.clear_generation, fallback.memory.clearGeneration),
        savedMemories,
      }
    : fallback.memory;

  const rawDictSnap = isRecord(raw.dictation) ? raw.dictation : null;
  const rawDictCfg = rawDictSnap && isRecord(rawDictSnap.config) ? rawDictSnap.config : null;
  const rawDictHud = rawDictSnap && isRecord(rawDictSnap.hud) ? rawDictSnap.hud : null;
  const rawOnboarding = rawDictCfg && isRecord(rawDictCfg.onboarding) ? rawDictCfg.onboarding : null;
  const fallbackSnap: HudSnapPosition = fallback.dictation.hudSnapPosition ?? 'bottom-center';
  const fallbackVoiceTarget: VoiceShortcutTarget = fallback.dictation.voiceShortcutTarget ?? 'chat';
  const dictation: DictationRuntimeState = {
    ...fallback.dictation,
    voiceShortcutTarget: rawDictCfg
      ? mapVoiceShortcutTargetFromRust(rawDictCfg.voice_shortcut_target, fallbackVoiceTarget)
      : fallbackVoiceTarget,
    enabled: rawDictCfg
      ? asBoolean(rawDictCfg.enabled, fallback.dictation.enabled)
      : asBoolean(raw.dictation_enabled, fallback.dictation.enabled),
    onboardingComplete: rawOnboarding
      ? asBoolean(rawOnboarding.completed, fallback.dictation.onboardingComplete)
      : asBoolean(raw.dictation_onboarding_completed, fallback.dictation.onboardingComplete),
    onboardingStep: rawOnboarding
      ? mapOnboardingStepFromRust(rawOnboarding.step, fallback.dictation.onboardingStep)
      : fallback.dictation.onboardingStep,
    microphoneStatus: rawDictSnap
      ? mapPermissionStatus(rawDictSnap.mic_permission, fallback.dictation.microphoneStatus)
      : fallback.dictation.microphoneStatus,
    accessibilityStatus: rawDictSnap
      ? mapPermissionStatus(rawDictSnap.accessibility_permission, fallback.dictation.accessibilityStatus)
      : fallback.dictation.accessibilityStatus,
    speechPermissionStatus: rawDictSnap
      ? mapPermissionStatus(rawDictSnap.speech_permission, fallback.dictation.speechPermissionStatus)
      : fallback.dictation.speechPermissionStatus,
    shortcut: rawDictCfg
      ? mapShortcutFromRust(rawDictCfg.primary_shortcut, fallback.dictation.shortcut)
      : fallback.dictation.shortcut,
    shortcutMode: rawDictCfg
      ? mapShortcutModeFromRust(rawDictCfg.shortcut_mode, fallback.dictation.shortcutMode)
      : fallback.dictation.shortcutMode,
    cancelKey: rawDictCfg
      ? mapCancelKeyFromRust(rawDictCfg.cancel_shortcut, fallback.dictation.cancelKey)
      : fallback.dictation.cancelKey,
    tapOrHoldEnabled: rawDictCfg
      ? asBoolean(rawDictCfg.tap_or_hold_in_tap_mode, fallback.dictation.tapOrHoldEnabled)
      : fallback.dictation.tapOrHoldEnabled,
    speechEngine: rawDictCfg
      ? mapEngineFromRust(rawDictCfg.engine, fallback.dictation.speechEngine)
      : fallback.dictation.speechEngine,
    languagePreference: rawDictCfg
      ? asString(rawDictCfg.locale, 'auto') || 'auto'
      : fallback.dictation.languagePreference,
    whisperModel: (() => {
      const rawModel = rawDictCfg ? asString(rawDictCfg.whisper_model, '') : '';
      if (rawModel === 'small' || rawModel === 'medium' || rawModel === 'base') {
        return rawModel;
      }
      return fallback.dictation.whisperModel ?? 'base';
    })(),
    downloadedWhisperModels: (() => {
      const rawModels =
        rawDictSnap?.downloaded_whisper_models ??
        rawDictSnap?.downloadedWhisperModels ??
        rawDictCfg?.downloaded_whisper_models ??
        rawDictCfg?.downloadedWhisperModels;
      if (Array.isArray(rawModels)) {
        return rawModels.filter((x): x is string => typeof x === 'string' && x.trim().length > 0);
      }
      return fallback.dictation.downloadedWhisperModels ?? [];
    })(),
    activeWhisperModel: (() => {
      const rawActive =
        rawDictSnap?.active_whisper_model ??
        rawDictSnap?.activeWhisperModel ??
        rawDictCfg?.active_whisper_model ??
        rawDictCfg?.activeWhisperModel;
      if (typeof rawActive === 'string' && rawActive.trim().length > 0) {
        return rawActive.trim();
      }
      if (rawActive === null) {
        return null;
      }
      return fallback.dictation.activeWhisperModel ?? null;
    })(),
    whisperLanguagePacks:
      rawDictCfg && Array.isArray(rawDictCfg.extra_whisper_languages)
        ? rawDictCfg.extra_whisper_languages.filter(
            (x): x is string => typeof x === 'string' && x.trim().length > 0,
          )
        : (fallback.dictation.whisperLanguagePacks ?? ['ru', 'en']),
    whisperInstalled: vmAddons.some((a) => a.id === 'whisper' && a.installed && !a.backoffNote),
    aiCleanupEnabled: rawDictCfg
      ? asBoolean(rawDictCfg.ai_cleanup, fallback.dictation.aiCleanupEnabled)
      : fallback.dictation.aiCleanupEnabled,
    avoidBluetoothMic: rawDictCfg
      ? asBoolean(rawDictCfg.avoid_bluetooth, fallback.dictation.avoidBluetoothMic)
      : fallback.dictation.avoidBluetoothMic,
    micWarmMode: rawDictCfg && !asBoolean(rawDictCfg.release_mic_when_idle, true) ? 'warm' : 'cold',
    inputDeviceId: rawDictCfg
      ? asString(
          rawDictCfg.preferred_mic_uid ??
            rawDictCfg.input_device_id ??
            rawDictCfg.input_device_uid ??
            rawDictCfg.device_uid,
          fallback.dictation.inputDeviceId,
        )
      : fallback.dictation.inputDeviceId,
    soundEffectsEnabled: rawDictCfg
      ? asBoolean(rawDictCfg.sound_effects, fallback.dictation.soundEffectsEnabled)
      : fallback.dictation.soundEffectsEnabled,
    soundVolume: rawDictCfg
      ? Math.round(asNumber(rawDictCfg.sound_volume, 0.5) * 100)
      : fallback.dictation.soundVolume,
    muteOtherAudio: rawDictCfg
      ? asBoolean(rawDictCfg.mute_other_audio, fallback.dictation.muteOtherAudio)
      : fallback.dictation.muteOtherAudio,
    hudPosition: rawDictCfg
      ? mapHudPositionFromRust(rawDictCfg.hud_position, fallback.dictation.hudPosition)
      : fallback.dictation.hudPosition,
    hudSnapPosition: rawDictCfg
      ? mapHudSnapPositionFromRust(
          rawDictCfg.hud_snap_position,
          rawDictCfg.hud_position,
          fallbackSnap,
        )
      : fallbackSnap,
    hudPlacement: rawDictCfg
      ? mapHudPlacementFromRust(rawDictCfg.hud_position, rawDictCfg.hud_placement, fallback.dictation.hudPlacement)
      : fallback.dictation.hudPlacement,
    processingStyle: rawDictCfg
      ? mapProcessingStyleFromRust(rawDictCfg.processing_style, fallback.dictation.processingStyle)
      : fallback.dictation.processingStyle,
    liveTypingEnabled: rawDictCfg
      ? asBoolean(rawDictCfg.live_typing, fallback.dictation.liveTypingEnabled)
      : fallback.dictation.liveTypingEnabled,
    restoreClipboard: rawDictCfg
      ? asBoolean(rawDictCfg.restore_clipboard, fallback.dictation.restoreClipboard)
      : fallback.dictation.restoreClipboard,
    copyOnlyMode: rawDictCfg
      ? asBoolean(rawDictCfg.copy_only, fallback.dictation.copyOnlyMode)
      : fallback.dictation.copyOnlyMode,
    hudPreviewPhase: rawDictHud
      ? mapHudPhaseFromRust(rawDictHud.phase, fallback.dictation.hudPreviewPhase)
      : fallback.dictation.hudPreviewPhase,
    hudPreviewCommitted: rawDictHud
      ? asString(rawDictHud.committed_text, fallback.dictation.hudPreviewCommitted)
      : fallback.dictation.hudPreviewCommitted,
    hudPreviewVolatile: rawDictHud
      ? asString(rawDictHud.volatile_text, fallback.dictation.hudPreviewVolatile)
      : fallback.dictation.hudPreviewVolatile,
  };

  const incidents: readonly IncidentItem[] = Array.isArray(raw.incidents)
    ? raw.incidents.filter(isRecord).map((inc) => ({
        id: asString(inc.id),
        title: asString(inc.title),
        detail: asString(inc.detail ?? inc.message),
        severity: (asString(inc.severity, 'warning') as IncidentItem['severity']),
        count: asNumber(inc.count, 1),
        firstSeenIso: asString(inc.first_seen_iso),
        lastSeenIso: asString(inc.last_seen_iso),
        resolved: asBoolean(inc.resolved, false),
      }))
    : fallback.incidents;

  const pendingConfirmations = Array.isArray(raw.pending_confirmations)
    ? normalizePendingConfirmations(raw.pending_confirmations)
    : fallback.pendingConfirmations ?? [];
  const activeConfirmation = pendingConfirmations[0] ?? fallback.activeConfirmation;

  const trayRaw = isRecord(raw.tray) ? raw.tray : null;
  const trayVisualState: TrayVisualState =
    trayRaw && typeof trayRaw.visual_state === 'string'
      ? (trayRaw.visual_state as TrayVisualState)
      : fallback.trayVisualState;

  const activeScreen: ScreenId = mapRustSectionToScreenId(
    raw.current_section,
    fallback.activeScreen,
  );

  // Derive natural UI states from live backend state
  const derivedHomeState =
    vmPhase === 'Failed' || incidents.some((i) => !i.resolved)
      ? 'error-recovery'
      : !models.activeProviderId
        ? 'step1-ai'
        : vmPhase === 'Provisioning'
          ? 'step2-pairing'
          : vmPhase === 'NotProvisioned'
            ? 'fresh'
            : 'step3-ready';

  const derivedModelState = models.oauthPending
    ? 'oauth-pending'
    : models.accounts.some((a) => a.connected)
      ? 'configured'
      : 'unconfigured';

  const derivedSecretsState =
    secrets.pendingRequests.length > 0
      ? 'agent-requested'
      : secrets.storedSecrets.length > 0
        ? 'stored-masked'
        : 'empty';

  const trayAgentState =
    trayRaw && typeof trayRaw.agent_state === 'string'
      ? trayRaw.agent_state.trim().toLowerCase()
      : '';
  const derivedTrayState =
    trayAgentState === 'attention'
      ? 'attention'
      : trayAgentState === 'update-ready' ||
          updates.stagedReadyToRestart ||
          Boolean(updates.appUpdateAvailable)
        ? 'update-ready'
        : vmPhase === 'Failed'
          ? 'error'
          : vmPhase === 'Provisioning' || vmPhase === 'Starting'
            ? 'booting'
            : vmPhase === 'Ready'
              ? 'running'
              : 'stopped';

  const derivedPluginsState = plugins.activeInstall
    ? 'install-progress'
    : plugins.vmAddons.some((a) => a.failureAttempts > 0 && a.backoffNote)
      ? 'failure-backoff'
      : 'install-progress';

  const derivedUpdatesState = updates.stagedReadyToRestart
    ? 'ready-restart'
    : updates.verifyingSignatures || updates.downloadProgressPercent !== null
      ? 'downloading-verifying'
      : updates.appUpdateAvailable
        ? 'update-available'
        : 'up-to-date';

  const rawProv = isRecord(raw.provisioning) ? raw.provisioning : null;
  const provPaused = rawProv ? asBoolean(rawProv.paused, false) : false;
  const provPausedStage = rawProv
    ? normalizePausedStage(rawProv.paused_stage ?? rawProv.pausedStage)
    : null;
  const rawProvError =
    vmPhase !== 'Ready' &&
    typeof raw.last_provisioning_error === 'string' &&
    raw.last_provisioning_error.trim().length > 0
      ? raw.last_provisioning_error.trim()
      : null;
  const provisioning: ProvisioningState = rawProv
    ? {
        ...fallback.provisioning,
        active:
          !provPaused &&
          (vmPhase === 'Provisioning' || asString(rawProv.phase) === 'Provisioning'),
        paused: provPaused,
        pausedStage: provPaused ? (provPausedStage ?? 'provisioning') : null,
        strategy: asBoolean(rawProv.golden_mode, false) ? 'golden-fast-path' : 'debian-13-fallback',
        progressFraction: asNumber(rawProv.fraction, fallback.provisioning.progressFraction),
        currentStep: mapProvisioningStepIndex(rawProv.step, fallback.provisioning.currentStep),
        currentLabel: asString(rawProv.message, fallback.provisioning.currentLabel),
        etaSeconds: typeof rawProv.eta_secs === 'number' ? rawProv.eta_secs : null,
        lastError: rawProvError,
      }
    : vmPhase === 'Provisioning'
      ? { ...fallback.provisioning, active: true, paused: false, pausedStage: null, lastError: null }
      : {
          ...fallback.provisioning,
          active: false,
          paused: false,
          pausedStage: null,
          progressFraction: 0,
          lastError: rawProvError,
        };

  const rawDesktopSettings = isRecord(raw.desktop_settings ?? raw.desktopSettings)
    ? ((raw.desktop_settings ?? raw.desktopSettings) as Record<string, unknown>)
    : null;
  const fallbackDesktop = fallback.desktopSettings ?? DEFAULT_DESKTOP_SETTINGS;
  const desktopSettings: DesktopSettings = rawDesktopSettings
    ? {
        hudOverlayEnabled: asBoolean(
          rawDesktopSettings.hud_overlay_enabled ?? rawDesktopSettings.hudOverlayEnabled,
          fallbackDesktop.hudOverlayEnabled,
        ),
        confirmOverlayEnabled: asBoolean(
          rawDesktopSettings.confirm_overlay_enabled ?? rawDesktopSettings.confirmOverlayEnabled,
          fallbackDesktop.confirmOverlayEnabled,
        ),
        replyToastEnabled: asBoolean(
          rawDesktopSettings.reply_toast_enabled ?? rawDesktopSettings.replyToastEnabled,
          fallbackDesktop.replyToastEnabled,
        ),
        trayPopoverEnabled: asBoolean(
          rawDesktopSettings.tray_popover_enabled ?? rawDesktopSettings.trayPopoverEnabled,
          fallbackDesktop.trayPopoverEnabled,
        ),
        overlayTransparency: normalizeOverlayTransparency(
          rawDesktopSettings.overlay_transparency ?? rawDesktopSettings.overlayTransparency,
          fallbackDesktop.overlayTransparency,
        ),
        overlaysAlwaysOnTop: asBoolean(
          rawDesktopSettings.overlays_always_on_top ?? rawDesktopSettings.overlaysAlwaysOnTop,
          fallbackDesktop.overlaysAlwaysOnTop,
        ),
        graphicsAcceleration: normalizeGraphicsAcceleration(
          rawDesktopSettings.graphics_acceleration ?? rawDesktopSettings.graphicsAcceleration,
          fallbackDesktop.graphicsAcceleration,
        ),
        minimizeToTray: asBoolean(
          rawDesktopSettings.minimize_to_tray ?? rawDesktopSettings.minimizeToTray,
          fallbackDesktop.minimizeToTray,
        ),
        launchAtLogin: asBoolean(
          rawDesktopSettings.launch_at_login ?? rawDesktopSettings.launchAtLogin,
          presence.launchAtLogin,
        ),
      }
    : { ...fallbackDesktop, launchAtLogin: presence.launchAtLogin };

  return {
    ...fallback,
    locale,
    themeMode,
    motionPreference,
    reducedMotion,
    activeScreen,
    provisioning,
    desktopSettings,
    activeStates: {
      ...fallback.activeStates,
      'screen-tray': derivedTrayState,
      'screen-home': derivedHomeState,
      'screen-model': derivedModelState,
      'screen-secrets': derivedSecretsState,
      'screen-dictation': dictation.enabled ? 'ready' : 'disabled',
      'screen-onboarding': dictation.onboardingStep,
      'screen-hud': dictation.hudPreviewPhase,
      'screen-plugins': derivedPluginsState,
      'screen-updates': derivedUpdatesState,
      'screen-host-desktop': hostDesktop.accessibilityGranted
        ? 'os-granted'
        : 'os-missing',
      'screen-messaging': telegramPolicy.tamperDiff?.detected
        ? 'tamper-seal'
        : telegramPolicy.fullAccessEnabled
          ? 'full-access'
          : !botFather.tokenConfigured
            ? 'bot-disabled-token'
            : 'bot-pairing',
    },
    oobe,
    trayVisualState,
    presence,
    vm,
    models,
    botFather,
    mtproto,
    telegramPolicy,
    telegramActivity,
    hostDesktop,
    secrets,
    plugins,
    memory,
    dictation,
    updates,
    incidents,
    pendingConfirmations,
    activeConfirmation,
  };
}

export function isTauriRuntime(): boolean {
  if (typeof window === 'undefined') {
    return false;
  }
  const win = window as unknown as {
    readonly __TAURI_INTERNALS__?: unknown;
    readonly __TAURI__?: unknown;
  };
  return Boolean(win.__TAURI_INTERNALS__ || win.__TAURI__);
}

function parseMcpImportSpec(spec: string | McpServerFormInput): {
  id: string;
  command: string;
  args: string[];
  declaredSecrets: string[];
  transport?: 'stdio' | 'streamable-http';
  url?: string;
  authToken?: string;
  headers?: Record<string, string>;
  env?: Record<string, string>;
} {
  if (typeof spec !== 'string') {
    const cleanId =
      spec.id
        .trim()
        .toLowerCase()
        .replace(/[^a-z0-9-_]/g, '-')
        .slice(0, 48) || 'custom-mcp';
    const rawUrl = spec.url?.trim() || undefined;
    const rawCmd = spec.command?.trim() || rawUrl || '';
    const transport: 'stdio' | 'streamable-http' =
      spec.transport ??
      (rawUrl || rawCmd.startsWith('http://') || rawCmd.startsWith('https://')
        ? 'streamable-http'
        : 'stdio');
    return {
      id: cleanId,
      command: rawCmd,
      args: spec.args ? [...spec.args] : [],
      declaredSecrets: spec.declaredSecrets ? [...spec.declaredSecrets] : [],
      transport,
      url: rawUrl,
      authToken: spec.authToken?.trim() || undefined,
      headers: spec.headers ? { ...spec.headers } : undefined,
      env: spec.env ? { ...spec.env } : undefined,
    };
  }
  const trimmed = spec.trim();
  if (trimmed.startsWith('{')) {
    try {
      const parsed = JSON.parse(trimmed) as Record<string, unknown>;
      if (isRecord(parsed.mcpServers)) {
        const firstEntry = Object.entries(parsed.mcpServers)[0];
        if (firstEntry && isRecord(firstEntry[1])) {
          const [name, cfg] = firstEntry;
          const url = typeof cfg.url === 'string' && cfg.url.trim() ? cfg.url.trim() : undefined;
          const headers = isRecord(cfg.headers)
            ? Object.fromEntries(
                Object.entries(cfg.headers).filter(
                  (entry): entry is [string, string] => typeof entry[1] === 'string',
                ),
              )
            : undefined;
          const env = isRecord(cfg.env)
            ? Object.fromEntries(
                Object.entries(cfg.env).filter(
                  (entry): entry is [string, string] => typeof entry[1] === 'string',
                ),
              )
            : undefined;
          return {
            id: name.toLowerCase().replace(/[^a-z0-9-_]/g, '-').slice(0, 48) || 'custom-mcp',
            command: asString(cfg.command || cfg.url),
            args: Array.isArray(cfg.args) ? cfg.args.filter((a): a is string => typeof a === 'string') : [],
            declaredSecrets: Array.isArray(cfg.declaredSecrets)
              ? cfg.declaredSecrets.filter((s): s is string => typeof s === 'string')
              : [],
            transport: url ? 'streamable-http' : 'stdio',
            url,
            headers,
            env,
          };
        }
      }
      const id = asString(parsed.id, 'custom-mcp');
      const url = typeof parsed.url === 'string' && parsed.url.trim() ? parsed.url.trim() : undefined;
      return {
        id: id.toLowerCase().replace(/[^a-z0-9-_]/g, '-').slice(0, 48) || 'custom-mcp',
        command: asString(parsed.command || parsed.url),
        args: Array.isArray(parsed.args) ? parsed.args.filter((a): a is string => typeof a === 'string') : [],
        declaredSecrets: [],
        transport: url ? 'streamable-http' : 'stdio',
        url,
      };
    } catch {
      // Fall through to command/URL parser
    }
  }

  const parts = trimmed.split(/\s+/).filter(Boolean);
  const command = parts[0] ?? '';
  const args = parts.slice(1);
  const isUrl = command.startsWith('http://') || command.startsWith('https://');
  const rawName = (args.find((a) => !a.startsWith('-')) ?? command)
    .replace(/^https?:\/\//, '')
    .replace(/^@/, '')
    .split(/[/:]/)[0] ?? 'custom-mcp';
  const id = rawName.toLowerCase().replace(/[^a-z0-9-_]/g, '-').slice(0, 48) || 'custom-mcp';

  return {
    id,
    command,
    args,
    declaredSecrets: [],
    transport: isUrl ? 'streamable-http' : 'stdio',
    url: isUrl ? command : undefined,
  };
}

class TauriDictatorLiberatedBridge implements DictatorLiberatedBridge {
  public readonly mode = 'tauri' as const;
  private cachedSnapshot: AppSnapshot | null = null;
  private localActiveScreen: ScreenId | null = null;
  private lastBackendScreen: ScreenId | null = null;
  private localActiveStates: Partial<{ [K in ScreenId]: ScreenStateMap[K] }> = {};
  private localUnsavedApiKeyDraft = '';
  private localSetupLabSpeed: 1 | 5 | 20 | null = null;
  private localOobeDismissed = false;

  private applyLocalOverlay(snap: AppSnapshot, fromBackend = true): AppSnapshot {
    if (fromBackend) {
      if (this.lastBackendScreen !== null && snap.activeScreen !== this.lastBackendScreen) {
        this.localActiveScreen = null;
      }
      this.lastBackendScreen = snap.activeScreen;
    }

    const mergedStates = {
      ...snap.activeStates,
      ...this.localActiveStates,
    } as AppSnapshot['activeStates'];

    return {
      ...snap,
      activeScreen: this.localActiveScreen ?? snap.activeScreen,
      activeStates: mergedStates,
      unsavedApiKeyDraft: this.localUnsavedApiKeyDraft,
      setupLabSpeed: this.localSetupLabSpeed ?? snap.setupLabSpeed,
      oobe: this.localOobeDismissed ? { ...snap.oobe, showOnLaunch: false } : snap.oobe,
    };
  }

  private async callCommand<T>(command: string, args?: Record<string, unknown>): Promise<T> {
    try {
      return await invoke<T>(command, args);
    } catch (error: unknown) {
      throw new Error(
        `Tauri command "${command}" failed: ${error instanceof Error ? error.message : String(error)}`,
      );
    }
  }

  private async refreshSnapshot(): Promise<AppSnapshot> {
    const base = this.cachedSnapshot ?? createEmptyProductionSnapshot();
    const raw = await this.callCommand<unknown>('get_app_snapshot');
    const normalized = normalizeTauriSnapshot(raw, base);
    const overlaid = this.applyLocalOverlay(normalized);
    this.cachedSnapshot = overlaid;
    return overlaid;
  }

  private async getBaseSnapshot(): Promise<AppSnapshot> {
    if (this.cachedSnapshot) {
      return this.applyLocalOverlay(this.cachedSnapshot, false);
    }
    return this.refreshSnapshot();
  }

  public async getSnapshot(): Promise<AppSnapshot> {
    return this.refreshSnapshot();
  }

  public subscribe<K extends BridgeEventName>(
    event: K,
    handler: (payload: BridgeEventMap[K]) => void,
  ): () => void {
    let unlisten: UnlistenFn | null = null;
    let disposed = false;

    void listen<unknown>(event, (evt) => {
      if (disposed) {
        return;
      }
      const p = evt.payload;
      const base = this.cachedSnapshot ?? createEmptyProductionSnapshot();

      if (event === 'app://snapshot-updated') {
        const normalized = normalizeTauriSnapshot(p, base);
        const overlaid = this.applyLocalOverlay(normalized);
        this.cachedSnapshot = overlaid;
        handler(overlaid as BridgeEventMap[K]);
        return;
      }

      if (event === 'system://appearance-changed' && isRecord(p)) {
        const themeMode =
          p.theme || p.themeMode
            ? asThemeMode(p.theme ?? p.themeMode, base.themeMode)
            : typeof p.dark_mode === 'boolean'
              ? (p.dark_mode ? 'dark' : 'light')
              : undefined;
        const normalized: BridgeEventMap['system://appearance-changed'] = {
          themeMode,
          reducedMotion:
            typeof p.reduce_motion === 'boolean'
              ? p.reduce_motion
              : typeof p.reducedMotion === 'boolean'
                ? p.reducedMotion
                : undefined,
          locale: p.locale ? asSupportedLocale(p.locale, base.locale) : undefined,
        };
        if (this.cachedSnapshot) {
          this.cachedSnapshot = {
            ...this.cachedSnapshot,
            themeMode: normalized.themeMode ?? this.cachedSnapshot.themeMode,
            reducedMotion: normalized.reducedMotion ?? this.cachedSnapshot.reducedMotion,
            locale: normalized.locale ?? this.cachedSnapshot.locale,
          };
        }
        handler(normalized as BridgeEventMap[K]);
        return;
      }

      if (event === 'telegram://mtproto-auth-state' && isRecord(p)) {
        const prevMtproto = this.cachedSnapshot?.mtproto;
        const prevExt = prevMtproto as unknown as {
          readonly displayName?: string | null;
          readonly avatarDataUrl?: string | null;
        } | undefined;
        const status: MtprotoAccountStatus = {
          ...(prevMtproto ?? createEmptyProductionSnapshot().mtproto),
          ...(p as unknown as Partial<MtprotoAccountStatus>),
          authStep: normalizeMtprotoAuthStep(
            p.authStep ?? p.auth_step,
            prevMtproto?.authStep ?? 'disconnected',
          ),
          ...{
            displayName:
              typeof p.displayName === 'string'
                ? p.displayName
                : typeof p.display_name === 'string'
                  ? p.display_name
                  : p.displayName === null || p.display_name === null
                    ? null
                    : prevExt?.displayName ?? null,
            avatarDataUrl:
              typeof p.avatarDataUrl === 'string'
                ? p.avatarDataUrl
                : typeof p.avatar_data_url === 'string'
                  ? p.avatar_data_url
                  : p.avatarDataUrl === null || p.avatar_data_url === null
                    ? null
                    : prevExt?.avatarDataUrl ?? null,
            aiToolsEnabled:
              typeof p.aiToolsEnabled === 'boolean'
                ? p.aiToolsEnabled
                : typeof p.ai_tools_enabled === 'boolean'
                  ? p.ai_tools_enabled
                  : prevMtproto?.aiToolsEnabled ?? true,
          },
        };
        if (this.cachedSnapshot) {
          this.cachedSnapshot = { ...this.cachedSnapshot, mtproto: status };
        }
        handler(status as BridgeEventMap[K]);
        return;
      }

      if (event === 'telegram://mtproto-qr-updated' && isRecord(p)) {
        const qrLoginUrl = asString(p.qrLoginUrl ?? p.qr_login_url);
        if (this.cachedSnapshot) {
          this.cachedSnapshot = {
            ...this.cachedSnapshot,
            mtproto: { ...this.cachedSnapshot.mtproto, qrLoginUrl },
          };
        }
        handler({ qrLoginUrl } as BridgeEventMap[K]);
        return;
      }

      if (event === 'vm://provisioning-progress' && isRecord(p)) {
        const fraction = asNumber(p.fraction, 0);
        const stepIdx = mapProvisioningStepIndex(p.step, base.provisioning.currentStep);
        const currentLabel = asString(p.message, base.provisioning.currentLabel);
        const paused = asBoolean(p.paused, false);
        const pausedStage = paused
          ? (normalizePausedStage(p.paused_stage ?? p.pausedStage) ?? 'provisioning')
          : null;
        const phaseStr = asString(p.phase);
        const isProvPhase = phaseStr === 'Provisioning';
        const isFailedPhase = phaseStr === 'Failed';
        const provErrText =
          typeof p.error === 'string' && p.error.trim().length > 0 ? p.error.trim() : null;
        const steps = base.provisioning.steps.map((st, idx) => {
          const oneBased = idx + 1;
          const status =
            oneBased < stepIdx
              ? ('done' as const)
              : oneBased === stepIdx && (isFailedPhase || Boolean(provErrText))
                ? ('failed' as const)
                : oneBased === stepIdx && paused
                  ? ('paused' as const)
                  : oneBased === stepIdx && isProvPhase
                    ? ('active' as const)
                    : ('pending' as const);
          return { ...st, status };
        });
        const prov: ProvisioningState = {
          ...base.provisioning,
          active: !paused && !isFailedPhase && !provErrText && isProvPhase,
          paused,
          pausedStage,
          strategy: asBoolean(p.golden_mode, true) ? 'golden-fast-path' : 'debian-13-fallback',
          progressFraction: fraction,
          currentStep: stepIdx,
          currentLabel,
          etaSeconds: typeof p.eta_secs === 'number' ? p.eta_secs : null,
          steps,
          lastError:
            isFailedPhase || provErrText
              ? (provErrText ?? base.provisioning.lastError ?? currentLabel ?? 'Workspace setup failed')
              : isProvPhase
                ? null
                : base.provisioning.lastError ?? null,
        };
        if (this.cachedSnapshot) {
          this.cachedSnapshot = { ...this.cachedSnapshot, provisioning: prov };
        }
        handler(prov as BridgeEventMap[K]);
        return;
      }

      if (event === 'vm://stats-updated' && isRecord(p)) {
        const processes: readonly VmProcessInfo[] = Array.isArray(p.processes)
          ? p.processes.filter(isRecord).map((proc) => ({
              pid: asNumber(proc.pid, 0),
              command: asString(proc.name ?? proc.command),
              cpuPercent: asNumber(proc.cpu_pct_x10, 0) / 10,
              rssMb: asNumber(proc.rss_mb, 0),
              cgroup: asBoolean(proc.is_service, false) ? 'system.service' : 'dictator-liberated-session',
            }))
          : base.vm.processes;
        const stats: VmStats = {
          ...base.vm,
          phase: asVmPhase(p.phase, base.vm.phase),
          cpuLoadPercent: asNumber(p.cpu_load_pct, base.vm.cpuLoadPercent),
          cpuCores: asNumber(p.cpu_cores, base.vm.cpuCores),
          ramUsedMb: asNumber(p.ram_used_mb, base.vm.ramUsedMb),
          ramMb: asNumber(p.ram_total_mb, base.vm.ramMb),
          diskUsedGb: asNumber(p.disk_used_gb, base.vm.diskUsedGb),
          diskGb: asNumber(p.disk_total_gb, base.vm.diskGb),
          uptimeSeconds: asNumber(p.uptime_secs, base.vm.uptimeSeconds),
          processes,
        };
        if (this.cachedSnapshot) {
          this.cachedSnapshot = { ...this.cachedSnapshot, vm: stats };
        }
        handler(stats as BridgeEventMap[K]);
        return;
      }

      if (event === 'vm://boot-progress' && isRecord(p)) {
        const label = asString(p.label);
        const percent = asNumber(p.percent, 0);
        if (this.cachedSnapshot) {
          this.cachedSnapshot = {
            ...this.cachedSnapshot,
            vm: {
              ...this.cachedSnapshot.vm,
              bootStageLabel: label || this.cachedSnapshot.vm.bootStageLabel,
              bootProgressPercent: percent,
            },
          };
        }
        handler({ label, percent } as BridgeEventMap[K]);
        return;
      }

      if (event === 'vm://console-line' && isRecord(p)) {
        const line = asString(p.line);
        if (this.cachedSnapshot && line) {
          this.cachedSnapshot = {
            ...this.cachedSnapshot,
            vm: {
              ...this.cachedSnapshot.vm,
              consoleLines: [...this.cachedSnapshot.vm.consoleLines.slice(-199), line],
            },
          };
        }
        handler({ line } as BridgeEventMap[K]);
        return;
      }

      if (event === 'vm://migration-progress' && isRecord(p)) {
        const migration: StorageMigrationState = {
          ...base.vm.storage,
          active: !asBoolean(p.completed, false),
          path: asString(p.destination, base.vm.storage.path),
          progressPercent: Math.round(asNumber(p.fraction, 0) * 100),
          usedBytes: asNumber(p.bytes_copied, 0),
        };
        if (this.cachedSnapshot) {
          this.cachedSnapshot = {
            ...this.cachedSnapshot,
            vm: { ...this.cachedSnapshot.vm, storage: migration },
          };
        }
        handler(migration as BridgeEventMap[K]);
        return;
      }

      if (event === 'plugin://install-progress' && isRecord(p)) {
        const addonId = asString(p.slug ?? p.addonId);
        const stageName = asString(p.stage);
        const lowerStage = stageName.toLowerCase();
        const errText =
          typeof p.error === 'string' && p.error.trim().length > 0 ? p.error.trim() : '';
        const baseLogs = Array.isArray(p.log_tail)
          ? p.log_tail.filter((x): x is string => typeof x === 'string')
          : [];
        const logLines =
          errText && !baseLogs.some((l) => l.includes(errText))
            ? [...baseLogs, errText]
            : baseLogs;
        const isTerminal =
          lowerStage === 'done' || lowerStage === 'failed' || lowerStage === 'cancelled';
        const stageIndexByName: Record<string, number> = {
          waiting: 1,
          stopping: 2,
          preparing: 3,
          booting: 4,
          network: 5,
          installing: 6,
          environment: 7,
          pip: 8,
          model: 9,
          service: 10,
          restarting: 11,
          done: 14,
          failed: 14,
          cancelled: 14,
        };
        const addonMeta = base.plugins.vmAddons.find((a) => a.id === addonId);
        const prevActive =
          base.plugins.activeInstall?.addonId === addonId ? base.plugins.activeInstall : null;
        const progress = {
          addonId,
          addonName: addonMeta?.name ?? prevActive?.addonName ?? addonId,
          sizeLabel: addonMeta?.sizeLabel ?? prevActive?.sizeLabel ?? '',
          stageIndex: stageIndexByName[lowerStage] ?? (isTerminal ? 14 : 6),
          stageTotal: 14 as const,
          stageName,
          progressPercent: Math.round(asNumber(p.fraction, 0) * 100),
          elapsedSeconds: asNumber(p.elapsed_secs, 0),
          logLines,
        };
        if (this.cachedSnapshot) {
          const updatedAddons = this.cachedSnapshot.plugins.vmAddons.map((a) => {
            if (a.id !== addonId) return a;
            if (lowerStage === 'failed') {
              return {
                ...a,
                installed: false,
                failureAttempts: Math.max(1, (a.failureAttempts || 0) + 1),
                backoffNote: errText || 'Component download failed',
              };
            }
            if (lowerStage === 'done') {
              return {
                ...a,
                installed: true,
                failureAttempts: 0,
                backoffNote: null,
              };
            }
            if (lowerStage === 'cancelled') {
              return a;
            }
            return {
              ...a,
              backoffNote: null,
            };
          });
          const nextDictation =
            addonId === 'whisper' && (lowerStage === 'failed' || lowerStage === 'done')
              ? { ...this.cachedSnapshot.dictation, whisperInstalled: lowerStage === 'done' }
              : this.cachedSnapshot.dictation;
          const nextVm =
            addonId === 'desktop' && (lowerStage === 'failed' || lowerStage === 'done')
              ? { ...this.cachedSnapshot.vm, desktopInstalled: lowerStage === 'done' }
              : this.cachedSnapshot.vm;
          this.cachedSnapshot = {
            ...this.cachedSnapshot,
            vm: nextVm,
            dictation: nextDictation,
            plugins: {
              ...this.cachedSnapshot.plugins,
              vmAddons: updatedAddons,
              activeInstall: isTerminal ? null : progress,
            },
          };
        }
        handler(progress as unknown as BridgeEventMap[K]);
        return;
      }

      if (event === 'dictation://hud-state' && isRecord(p)) {
        const rawNotice = asString(p.transient_notice ?? p.transientNotice ?? p.noticeKind).trim();
        const knownNoticeKinds = new Set<string>([
          'copy-only',
          'password-field',
          'focus-moved',
          'vm-desktop',
          'short-hold',
        ]);
        const noticeKind: HudNoticeKind | null = knownNoticeKinds.has(rawNotice)
          ? (rawNotice as HudNoticeKind)
          : null;
        const transientNotice = rawNotice.length > 0 ? rawNotice : null;
        const hudPayload: BridgeEventMap['dictation://hud-state'] = {
          phase: mapHudPhaseFromRust(p.phase, base.dictation.hudPreviewPhase),
          rmsLevel: asNumber(p.rms_level ?? p.rmsLevel, 0),
          peakLevel: asNumber(p.peak_level ?? p.peakLevel, 0),
          committedText: asString(p.committed_text ?? p.committedText),
          volatileText: asString(p.volatile_text ?? p.volatileText),
          rtl: asBoolean(p.rtl, false),
          noticeKind,
          transientNotice,
          animStyle: mapProcessingStyleFromRust(p.anim_style ?? p.animStyle, 'Flow'),
        };
        if (this.cachedSnapshot) {
          this.cachedSnapshot = {
            ...this.cachedSnapshot,
            dictation: {
              ...this.cachedSnapshot.dictation,
              hudPreviewPhase: hudPayload.phase,
              hudPreviewRms: hudPayload.rmsLevel,
              hudPreviewCommitted: hudPayload.committedText,
              hudPreviewVolatile: hudPayload.volatileText,
              hudPreviewNoticeKind: hudPayload.noticeKind,
            },
          };
        }
        handler(hudPayload as BridgeEventMap[K]);
        return;
      }

      if (event === 'confirm://prompt-opened' && isRecord(p)) {
        const rawTg = p.telegram_preview ?? p.telegramPreview;
        const telegramPreview = isRecord(rawTg)
          ? {
              actionLabel: asString(rawTg.actionLabel ?? rawTg.action_label, 'Telegram action'),
              chatId: asNumber(rawTg.chatId ?? rawTg.chat_id, 0),
              recipientName: asString(rawTg.recipientName ?? rawTg.recipient_name, 'Telegram Chat'),
              recipientUsername:
                typeof (rawTg.recipientUsername ?? rawTg.recipient_username) === 'string'
                  ? asString(rawTg.recipientUsername ?? rawTg.recipient_username)
                  : null,
              recipientAvatarDataUrl:
                typeof (rawTg.recipientAvatarDataUrl ?? rawTg.recipient_avatar_data_url) === 'string'
                  ? asString(rawTg.recipientAvatarDataUrl ?? rawTg.recipient_avatar_data_url)
                  : null,
              messageText:
                typeof (rawTg.messageText ?? rawTg.message_text) === 'string'
                  ? asString(rawTg.messageText ?? rawTg.message_text)
                  : null,
            }
          : null;
        const req: RuntimeConfirmRequest = {
          id: asString(p.token_hex ?? p.id),
          title: asString(p.title),
          toolLabel: asString(p.action ?? p.toolLabel),
          callerOrigin: 'Agent',
          detailBody: asString(p.detail_payload ?? p.detailBody),
          allowRememberCheckbox: asBoolean(p.remember_supported ?? p.allowRememberCheckbox, true),
          dualChannelActive: asBoolean(p.allow_remote_channel ?? p.dualChannelActive, false),
          botWinnerState: 'active',
          winnerOutcome: 'pending',
          botTokenHex: asString(p.token_hex ?? p.botTokenHex),
          telegramPreview,
        };
        if (this.cachedSnapshot) {
          this.cachedSnapshot = {
            ...this.cachedSnapshot,
            activeConfirmation: req,
            pendingConfirmations: [
              ...(this.cachedSnapshot.pendingConfirmations ?? []).filter((c) => c.id !== req.id),
              req,
            ],
          };
        }
        handler(req as BridgeEventMap[K]);
        return;
      }

      if (event === 'confirm://prompt-resolved' && isRecord(p)) {
        const tokenHex = asString(p.token_hex ?? p.id);
        const resolved: BridgeEventMap['confirm://prompt-resolved'] = {
          id: tokenHex,
          winner: asString(p.channel).toLowerCase().includes('bot') ? 'bot' : 'desktop',
          outcome: asString(p.outcome).toLowerCase().includes('approve') ? 'approved' : 'declined',
        };
        if (this.cachedSnapshot) {
          const remaining = (this.cachedSnapshot.pendingConfirmations ?? []).filter(
            (c) => c.id !== tokenHex,
          );
          this.cachedSnapshot = {
            ...this.cachedSnapshot,
            pendingConfirmations: remaining,
            activeConfirmation: remaining[0] ?? EMPTY_CONFIRMATION,
          };
        }
        handler(resolved as BridgeEventMap[K]);
        return;
      }

      if (event === 'log://activity-appended' && isRecord(p)) {
        const line = asString(p.line);
        if (this.cachedSnapshot && line) {
          this.cachedSnapshot = {
            ...this.cachedSnapshot,
            vm: {
              ...this.cachedSnapshot.vm,
              activityLines: [...this.cachedSnapshot.vm.activityLines.slice(-399), line],
            },
          };
        }
        handler({ line } as BridgeEventMap[K]);
        return;
      }

      if (event === 'dictator-liberated://chat-stream') {
        const normalized = normalizeChatStreamEvent(p);
        if (normalized) {
          handler(normalized as BridgeEventMap[K]);
        }
        return;
      }

      if (event === 'dictator-liberated://voice-dispatched' && isRecord(p)) {
        const rawPos = p.queuedPosition ?? p.queued_position;
        const payload: BridgeEventMap['dictator-liberated://voice-dispatched'] = {
          conversationId: asString(p.conversationId ?? p.conversation_id),
          title: asString(p.title),
          queuedPosition: typeof rawPos === 'number' && Number.isFinite(rawPos) ? rawPos : null,
          ...(typeof p.preview === 'string' ? { preview: p.preview } : {}),
        };
        handler(payload as BridgeEventMap[K]);
        return;
      }

      if (event === 'dictator-liberated://live-transcript' && isRecord(p)) {
        const rawPhase = asString(p.phase, 'listening').toLowerCase();
        const phase: BridgeEventMap['dictator-liberated://live-transcript']['phase'] =
          rawPhase === 'transcribing' || rawPhase === 'done' || rawPhase === 'error'
            ? rawPhase
            : 'listening';
        const payload: BridgeEventMap['dictator-liberated://live-transcript'] = {
          committedText: asString(p.committedText ?? p.committed_text),
          volatileText: asString(p.volatileText ?? p.volatile_text),
          phase,
        };
        handler(payload as BridgeEventMap[K]);
        return;
      }

      if (event === 'dictator-liberated://chat-insert-draft' && isRecord(p)) {
        const payload: BridgeEventMap['dictator-liberated://chat-insert-draft'] = {
          text: asString(p.text),
          focus: asBoolean(p.focus, true),
        };
        handler(payload as BridgeEventMap[K]);
        return;
      }

      handler(p as BridgeEventMap[K]);
    })
      .then((fn) => {
        if (disposed) {
          fn();
        } else {
          unlisten = fn;
        }
      })
      .catch(() => {
        // Ignore if event channel is unavailable during teardown
      });

    let unlistenOauth: UnlistenFn | null = null;
    if (event === 'app://snapshot-updated') {
      void listen<unknown>('oauth://completed', () => {
        if (disposed) return;
        void this.refreshSnapshot()
          .then((next) => {
            if (!disposed) {
              handler(next as BridgeEventMap[K]);
            }
          })
          .catch(() => undefined);
      })
        .then((fn) => {
          if (disposed) {
            fn();
          } else {
            unlistenOauth = fn;
          }
        })
        .catch(() => {
          // Ignore if oauth event channel unavailable
        });
    }

    return () => {
      disposed = true;
      if (unlisten) {
        unlisten();
      }
      if (unlistenOauth) {
        unlistenOauth();
      }
    };
  }

  public async navigate<K extends ScreenId>(
    screen: K,
    state?: ScreenStateMap[K],
  ): Promise<AppSnapshot> {
    const prevScreen = this.localActiveScreen ?? this.cachedSnapshot?.activeScreen ?? 'screen-home';
    if (prevScreen === 'screen-model' && screen !== 'screen-model') {
      this.localUnsavedApiKeyDraft = '';
    }
    this.localActiveScreen = screen;
    if (state) {
      this.localActiveStates = { ...this.localActiveStates, [screen]: state };
    } else if (screen in this.localActiveStates) {
      const nextStates = { ...this.localActiveStates };
      delete nextStates[screen];
      this.localActiveStates = nextStates;
    }
    await this.callCommand('open_settings_target', {
      section: screen,
      subtab: state ?? null,
      anchor: null,
    }).catch(() => undefined);
    const base = await this.getBaseSnapshot();
    const next = this.applyLocalOverlay(base, false);
    this.cachedSnapshot = next;
    return next;
  }

  public async setScreenState<K extends ScreenId>(
    screen: K,
    state: ScreenStateMap[K],
  ): Promise<AppSnapshot> {
    this.localActiveStates = { ...this.localActiveStates, [screen]: state };
    const base = await this.getBaseSnapshot();
    const next = this.applyLocalOverlay(base, false);
    this.cachedSnapshot = next;
    return next;
  }

  public async setLocale(locale: SupportedLocale): Promise<AppSnapshot> {
    await this.callCommand('set_presence_prefs', { prefs: { locale } });
    return this.refreshSnapshot();
  }

  public async setThemeMode(themeMode: ThemeMode): Promise<AppSnapshot> {
    await this.callCommand('set_presence_prefs', { prefs: { themeMode } });
    return this.refreshSnapshot();
  }

  public async setMotionPreference(motionPreference: MotionPreference): Promise<AppSnapshot> {
    await this.callCommand('set_presence_prefs', {
      prefs: {
        reduceMotion: motionPreference === 'reduce',
        motionPreference,
      },
    });
    return this.refreshSnapshot();
  }

  public async setPresencePrefs(prefs: Partial<PresencePrefs>): Promise<AppSnapshot> {
    await this.callCommand('set_presence_prefs', {
      prefs: {
        launchAtLogin: prefs.launchAtLogin,
        keepAwake: prefs.keepRunningInTray,
        trayOnly: prefs.trayModeOnly,
        autoStartVm: prefs.autoStartVm,
      },
    });
    return this.refreshSnapshot();
  }

  public async setDesktopSettings(patch: Partial<DesktopSettings>): Promise<AppSnapshot> {
    const raw = await this.callCommand<unknown>('set_desktop_settings', {
      settings: patch,
    });
    const base = this.cachedSnapshot ?? createEmptyProductionSnapshot();
    if (isRecord(raw)) {
      const normalized = normalizeTauriSnapshot(raw, base);
      const overlaid = this.applyLocalOverlay(normalized);
      this.cachedSnapshot = overlaid;
      return overlaid;
    }
    return this.refreshSnapshot();
  }

  public async quitApp(): Promise<void> {
    await this.callCommand('quit_app');
  }

  public async openExternalUrl(url: string): Promise<void> {
    await this.callCommand('open_external_url', { url });
  }

  public async revealInFileManager(path: string): Promise<void> {
    await this.callCommand('reveal_in_file_manager', { path: path || null });
  }

  public async startProvisioning(): Promise<AppSnapshot> {
    await this.callCommand('start_provisioning', { force: false });
    return this.refreshSnapshot();
  }

  public async pauseWorkspaceSetup(): Promise<AppSnapshot> {
    const raw = await this.callCommand<unknown>('pause_workspace_setup');
    const base = this.cachedSnapshot ?? createEmptyProductionSnapshot();
    if (isRecord(raw) && (isFrontendSnapshot(raw) || 'vm_phase' in raw || 'provisioning' in raw)) {
      const normalized = normalizeTauriSnapshot(raw, base);
      this.cachedSnapshot = this.applyLocalOverlay(normalized);
      return this.cachedSnapshot;
    }
    return this.refreshSnapshot();
  }

  public async resumeWorkspaceSetup(): Promise<AppSnapshot> {
    const raw = await this.callCommand<unknown>('resume_workspace_setup');
    const base = this.cachedSnapshot ?? createEmptyProductionSnapshot();
    if (isRecord(raw) && (isFrontendSnapshot(raw) || 'vm_phase' in raw || 'provisioning' in raw)) {
      const normalized = normalizeTauriSnapshot(raw, base);
      this.cachedSnapshot = this.applyLocalOverlay(normalized);
      return this.cachedSnapshot;
    }
    return this.refreshSnapshot();
  }

  public async startVm(): Promise<AppSnapshot> {
    await this.callCommand('start_vm', { fresh: false });
    return this.refreshSnapshot();
  }

  public async stopVm(): Promise<AppSnapshot> {
    await this.callCommand('stop_vm');
    return this.refreshSnapshot();
  }

  public async restartVm(): Promise<AppSnapshot> {
    await this.callCommand('restart_vm');
    return this.refreshSnapshot();
  }

  public async resetVmDisk(): Promise<AppSnapshot> {
    await this.callCommand('reset_vm_disk');
    return this.refreshSnapshot();
  }

  public async removeVm(): Promise<AppSnapshot> {
    await this.callCommand('remove_vm');
    return this.refreshSnapshot();
  }

  public async setVmResources(patch: {
    cpuCores?: number;
    ramMb?: number;
    addDiskGb?: number;
  }): Promise<AppSnapshot> {
    const base = await this.getBaseSnapshot();
    const cpus = patch.cpuCores ?? base.vm.cpuCores;
    const ramMb = patch.ramMb ?? base.vm.ramMb;
    const diskGb = base.vm.diskGb + (patch.addDiskGb ?? 0);
    await this.callCommand('set_vm_resources', { cpus, ramMb, diskGb });
    return this.refreshSnapshot();
  }

  public async pickVmSharedFolder(): Promise<string | null> {
    const picked = await this.callCommand<string | null>('pick_vm_shared_folder');
    return typeof picked === 'string' && picked.trim().length > 0 ? picked : null;
  }

  public async addVmSharedFolder(input: {
    hostPath: string;
    name?: string;
    readOnly?: boolean;
  }): Promise<AppSnapshot> {
    await this.callCommand('add_vm_shared_folder', {
      hostPath: input.hostPath,
      name: input.name ?? null,
      readOnly: Boolean(input.readOnly),
    });
    return this.refreshSnapshot();
  }

  public async updateVmSharedFolder(id: string, readOnly: boolean): Promise<AppSnapshot> {
    await this.callCommand('update_vm_shared_folder', { id, readOnly });
    return this.refreshSnapshot();
  }

  public async removeVmSharedFolder(id: string): Promise<AppSnapshot> {
    await this.callCommand('remove_vm_shared_folder', { id });
    return this.refreshSnapshot();
  }

  public async execVmConsole(command: string): Promise<AppSnapshot> {
    await this.callCommand('exec_vm_console', { command });
    return this.refreshSnapshot();
  }

  public async vmTtyExec(command: string, cwd?: string): Promise<VmTtyExecResult> {
    const raw = await this.callCommand<unknown>('vm_tty_exec', {
      command,
      cwd: cwd ?? null,
    });
    const rec = isRecord(raw) ? raw : {};
    return {
      stdout: asString(rec.stdout),
      stderr: asString(rec.stderr),
      exitCode: asNumber(rec.exitCode ?? rec.exit_code, 0),
      cwd: asString(rec.cwd, cwd ?? '/home/dictator-liberated'),
      user: asString(rec.user, 'dictator-liberated'),
    };
  }

  public async vmTtyReset(): Promise<VmTtyExecResult> {
    const raw = await this.callCommand<unknown>('vm_tty_reset');
    const rec = isRecord(raw) ? raw : {};
    return {
      stdout: asString(rec.stdout),
      stderr: asString(rec.stderr),
      exitCode: asNumber(rec.exitCode ?? rec.exit_code, 0),
      cwd: asString(rec.cwd, '/home/dictator-liberated'),
      user: asString(rec.user, 'dictator-liberated'),
    };
  }

  public async killVmProcess(pid: number): Promise<AppSnapshot> {
    await this.callCommand('kill_vm_process', { pid });
    return this.refreshSnapshot();
  }

  public async installVmPackages(source: 'apt' | 'pip', names: string): Promise<AppSnapshot> {
    const packages = names
      .split(/[\s,]+/)
      .map((s) => s.trim())
      .filter(Boolean);
    await this.callCommand('install_vm_packages', { source, packages });
    return this.refreshSnapshot();
  }

  public async restorePreResetCopy(slotId: string): Promise<AppSnapshot> {
    await this.callCommand('restore_pre_reset_copy', { fileName: slotId });
    return this.refreshSnapshot();
  }

  public async deletePreResetCopy(slotId: string): Promise<AppSnapshot> {
    await this.callCommand('delete_pre_reset_copy', { fileName: slotId });
    return this.refreshSnapshot();
  }

  public async migrateVmStorage(targetPath: string): Promise<AppSnapshot> {
    await this.callCommand('migrate_vm_storage', { destinationPath: targetPath });
    return this.refreshSnapshot();
  }

  public async revertLocalStorage(): Promise<AppSnapshot> {
    await this.callCommand('revert_local_storage');
    return this.refreshSnapshot();
  }

  public async setDesktopTakeover(active: boolean): Promise<AppSnapshot> {
    await this.callCommand('set_desktop_takeover', { active });
    return this.refreshSnapshot();
  }

  public async openDetachedDesktop(): Promise<AppSnapshot> {
    await this.callCommand('open_detached_desktop');
    return this.refreshSnapshot();
  }

  public async closeDetachedDesktop(): Promise<AppSnapshot> {
    await this.callCommand('close_detached_desktop');
    return this.refreshSnapshot();
  }

  public async attachDesktopViewport(): Promise<AppSnapshot> {
    await this.callCommand('attach_desktop_viewport');
    return this.refreshSnapshot();
  }

  public async setUnsavedApiKeyDraft(draft: string): Promise<AppSnapshot> {
    this.localUnsavedApiKeyDraft = draft;
    const base = await this.getBaseSnapshot();
    const next = this.applyLocalOverlay(base, false);
    this.cachedSnapshot = next;
    return next;
  }

  public async clearUnsavedApiKeyDraft(): Promise<AppSnapshot> {
    this.localUnsavedApiKeyDraft = '';
    const base = await this.getBaseSnapshot();
    const next = this.applyLocalOverlay(base, false);
    this.cachedSnapshot = next;
    return next;
  }

  public async connectApiKeyProvider(kind: ProviderKind, apiKey: string): Promise<AppSnapshot> {
    const providerId = kind;
    await this.callCommand('connect_api_key_provider', {
      providerId,
      apiKey,
      baseUrl: null,
    });
    this.localUnsavedApiKeyDraft = '';
    await this.fetchProviderModels(providerId).catch(() => undefined);
    return this.refreshSnapshot();
  }

  public async connectLocalProvider(
    kind: 'local-ollama' | 'local-lmstudio' | 'local-omniroute',
    url: string,
  ): Promise<AppSnapshot> {
    const providerId = mapLocalProviderId(kind);
    await this.callCommand('connect_local_provider', {
      providerId,
      baseUrl: url,
    });
    await this.fetchProviderModels(providerId, url).catch(() => undefined);
    return this.refreshSnapshot();
  }

  public async connectCustomEndpoint(params: {
    id?: string;
    displayName: string;
    baseUrl: string;
    protocol: ProtocolFamily;
    modelId: string;
    apiKey: string;
  }): Promise<AppSnapshot> {
    const explicitId = params.id?.trim() || null;
    const snap = await this.callCommand<unknown>('connect_custom_endpoint', {
      input: {
        id: explicitId,
        name: params.displayName.trim() || null,
        baseUrl: params.baseUrl.trim(),
        dialect: params.protocol === 'chat-completions' ? 'chatcompletions' : params.protocol,
        model: params.modelId.trim() || null,
        apiKey: params.apiKey.trim() || null,
      },
    });
    this.localUnsavedApiKeyDraft = '';
    const base = this.cachedSnapshot ?? createEmptyProductionSnapshot();
    let refreshed: AppSnapshot;
    if (isRecord(snap) && (isFrontendSnapshot(snap) || 'vm_phase' in snap || 'providers' in snap)) {
      const normalized = normalizeTauriSnapshot(snap, base);
      this.cachedSnapshot = this.applyLocalOverlay(normalized);
      refreshed = this.cachedSnapshot;
    } else {
      refreshed = await this.refreshSnapshot();
    }
    const targetProviderId = explicitId ?? refreshed.models.activeProviderId ?? undefined;
    if (targetProviderId) {
      await this.fetchProviderModels(targetProviderId, params.baseUrl.trim()).catch(() => undefined);
      return this.refreshSnapshot();
    }
    return refreshed;
  }

  public async activateProvider(providerId: string): Promise<AppSnapshot> {
    await this.callCommand('activate_provider', { providerId });
    await this.fetchProviderModels(providerId).catch(() => undefined);
    return this.refreshSnapshot();
  }

  public async removeProvider(providerId: string): Promise<AppSnapshot> {
    await this.callCommand('remove_provider', { providerId });
    return this.refreshSnapshot();
  }

  private normalizeAgentProfileFiles(raw: unknown): AgentProfileFiles {
    const rec = isRecord(raw) ? raw : {};
    const profileDir = asString(rec.profileDir ?? rec.profile_dir);
    const rawFiles = Array.isArray(rec.files) ? rec.files : [];
    const files: AgentProfileFileInfo[] = rawFiles
      .filter(isRecord)
      .map((item) => {
        const rawId = asString(item.id).toLowerCase();
        const id: AgentProfileFileInfo['id'] =
          rawId === 'user' ? 'user' : rawId === 'memory' ? 'memory' : 'soul';
        const fallbackName =
          id === 'soul' ? 'SOUL.md' : id === 'user' ? 'USER.md' : 'MEMORY.md';
        const rawUpdated = item.updatedAt ?? item.updated_at;
        return {
          id,
          fileName: asString(item.fileName ?? item.file_name, fallbackName),
          path: asString(item.path),
          exists: asBoolean(item.exists, false),
          sizeBytes: asNumber(item.sizeBytes ?? item.size_bytes, 0),
          updatedAt: typeof rawUpdated === 'string' && rawUpdated.length > 0 ? rawUpdated : null,
        };
      });
    return { profileDir, files };
  }

  public async getAgentProfileFiles(): Promise<AgentProfileFiles> {
    const raw = await this.callCommand<unknown>('get_agent_profile_files');
    return this.normalizeAgentProfileFiles(raw);
  }

  public async openAgentProfileFile(target: AgentProfileTarget): Promise<AgentProfileFiles> {
    const raw = await this.callCommand<unknown>('open_agent_profile_file', { target });
    return this.normalizeAgentProfileFiles(raw);
  }

  public async fetchProviderModels(
    providerId?: string,
    baseUrl?: string,
    apiKey?: string,
  ): Promise<AppSnapshot> {
    const res = await this.callCommand<unknown>('fetch_provider_models', {
      providerId: providerId ?? null,
      baseUrl: baseUrl ?? null,
      apiKey: apiKey ?? null,
    });
    const refreshed = await this.refreshSnapshot();
    if (isRecord(res) && Array.isArray(res.models)) {
      const models = normalizeModelDescriptors(res.models);
      const next: AppSnapshot = {
        ...refreshed,
        models: {
          ...refreshed.models,
          availableModels: models,
          modelsFetchError: typeof res.error === 'string' ? res.error : null,
        },
      };
      this.cachedSnapshot = next;
      return next;
    }
    return refreshed;
  }

  public async startNormahubOAuth(): Promise<AppSnapshot> {
    await this.callCommand('start_normahub_oauth');
    return this.refreshSnapshot();
  }

  public async cancelOAuth(): Promise<AppSnapshot> {
    await this.callCommand('cancel_oauth');
    return this.refreshSnapshot();
  }

  public async setModelConfig(patch: Partial<ModelConfigState>): Promise<AppSnapshot> {
    const input: Record<string, unknown> = {};
    if (patch.primaryModelId !== undefined) input.primaryModel = patch.primaryModelId;
    if (patch.fastLaneModelId !== undefined) input.fastLaneModel = patch.fastLaneModelId ?? '';
    if (patch.autoFastLaneRouting !== undefined) input.autoSpeedRouting = patch.autoFastLaneRouting;
    if (patch.reasoningEffort !== undefined) input.reasoningEffort = patch.reasoningEffort;
    if (patch.priorityProcessingSpeed !== undefined) {
      input.serviceTier = patch.priorityProcessingSpeed ? 'priority' : 'default';
    }
    if (patch.dailyQuotaLimit !== undefined) input.dailyRequestLimit = patch.dailyQuotaLimit;
    if (patch.autoCompactTokens !== undefined) input.autoCompactTokens = patch.autoCompactTokens;
    if (patch.vmInternetEnabled !== undefined) input.vmInternet = patch.vmInternetEnabled;
    if (patch.autoApproveVmCommands !== undefined) input.vmAutoApprove = patch.autoApproveVmCommands;
    if (patch.backgroundReportReview !== undefined) {
      input.backgroundReportReview = patch.backgroundReportReview;
    }

    const raw = await this.callCommand<unknown>('set_model_config', { input });
    if (isRecord(raw)) {
      const base = this.cachedSnapshot ?? createEmptyProductionSnapshot();
      const normalized = normalizeTauriSnapshot(raw, base);
      const overlaid = this.applyLocalOverlay(normalized);
      this.cachedSnapshot = overlaid;
      return overlaid;
    }
    return this.refreshSnapshot();
  }

  public async runModelProbe(modelId?: string, prompt?: string): Promise<AppSnapshot> {
    const res = await this.callCommand<unknown>('run_model_probe', {
      modelId: modelId ?? null,
      prompt: prompt ?? null,
    });
    const refreshed = await this.refreshSnapshot();
    if (isRecord(res)) {
      const next: AppSnapshot = {
        ...refreshed,
        models: {
          ...refreshed.models,
          lastProbeResult: {
            ok: asBoolean(res.ok, false),
            providerId: asString(res.provider_id),
            model: asString(res.model),
            latencyMs: asNumber(res.latency_ms, 0),
            message: asString(res.message),
          },
        },
      };
      this.cachedSnapshot = next;
      return next;
    }
    return refreshed;
  }

  public async runEvalSuite(suite = 'default'): Promise<AppSnapshot> {
    await this.callCommand('run_eval_suite', { suite });
    return this.refreshSnapshot();
  }

  public async completeOobe(): Promise<AppSnapshot> {
    this.localOobeDismissed = true;
    const raw = await this.callCommand<unknown>('complete_oobe');
    const base = this.cachedSnapshot ?? createEmptyProductionSnapshot();
    const normalized = normalizeTauriSnapshot(raw, base);
    this.cachedSnapshot = this.applyLocalOverlay(normalized);
    return this.cachedSnapshot;
  }

  public async skipOobe(): Promise<AppSnapshot> {
    this.localOobeDismissed = true;
    const raw = await this.callCommand<unknown>('skip_oobe');
    const base = this.cachedSnapshot ?? createEmptyProductionSnapshot();
    const normalized = normalizeTauriSnapshot(raw, base);
    this.cachedSnapshot = this.applyLocalOverlay(normalized);
    return this.cachedSnapshot;
  }

  public async reopenOobe(): Promise<AppSnapshot> {
    this.localOobeDismissed = false;
    const raw = await this.callCommand<unknown>('reopen_oobe');
    const base = this.cachedSnapshot ?? createEmptyProductionSnapshot();
    const normalized = normalizeTauriSnapshot(raw, base);
    this.cachedSnapshot = this.applyLocalOverlay(normalized);
    return this.cachedSnapshot;
  }

  public async saveBotToken(token: string): Promise<AppSnapshot> {
    await this.callCommand('save_bot_token', { token });
    return this.refreshSnapshot();
  }

  public async removeBotToken(): Promise<AppSnapshot> {
    await this.callCommand('remove_bot_token');
    return this.refreshSnapshot();
  }

  public async setBotEnabled(enabled: boolean): Promise<AppSnapshot> {
    await this.callCommand('set_bot_enabled', { enabled });
    return this.refreshSnapshot();
  }

  public async startBotPairing(): Promise<AppSnapshot> {
    await this.callCommand('start_bot_pairing');
    return this.refreshSnapshot();
  }

  public async completeBotPairingSimulated(): Promise<AppSnapshot> {
    await this.callCommand('get_bot_status');
    return this.refreshSnapshot();
  }

  public async cancelBotPairing(): Promise<AppSnapshot> {
    await this.callCommand('cancel_bot_pairing');
    return this.refreshSnapshot();
  }

  public async disconnectBot(): Promise<AppSnapshot> {
    await this.callCommand('disconnect_bot');
    return this.refreshSnapshot();
  }

  public async updateTelegramPermissions(
    patch: Partial<TelegramPermissionsPolicy>,
  ): Promise<AppSnapshot> {
    const perActionRules: Record<string, PolicyRuleDecision> = {};
    if (patch.readSearchRule) {
      perActionRules.read_messages = patch.readSearchRule;
      perActionRules.search_messages = patch.readSearchRule;
    }
    if (patch.sendMessageFileRule) {
      perActionRules.send_message = patch.sendMessageFileRule;
      perActionRules.send_file = patch.sendMessageFileRule;
    }
    await this.callCommand('update_telegram_permissions', {
      update: {
        enabled: patch.agentInMessagingEnabled,
        fullAccess: patch.fullAccessEnabled,
        savedMessagesRule: patch.savedMessagesRule,
        maxMessagesPerRead: patch.maxMessagesPerRead,
        perActionRules: Object.keys(perActionRules).length > 0 ? perActionRules : undefined,
        ...(patch.autoResponder !== undefined ? { autoResponder: patch.autoResponder } : {}),
      },
    });
    return this.refreshSnapshot();
  }

  public async listMtprotoContacts(
    forceRefresh = false,
  ): Promise<readonly import('./types').TelegramContactItem[]> {
    const raw = await this.callCommand<unknown>('list_mtproto_contacts', {
      forceRefresh,
    });
    if (!Array.isArray(raw)) {
      return [];
    }
    return raw
      .filter(isRecord)
      .map((c) => {
        const rawUname = asString(c.username, '').trim();
        const rawPhone = asString(c.phoneMasked ?? c.phone_masked, '').trim();
        const rawAv = asString(c.avatarDataUrl ?? c.avatar_data_url, '').trim();
        return {
          userId: asNumber(c.userId ?? c.user_id, 0),
          displayName: asString(c.displayName ?? c.display_name, 'Contact'),
          ...(rawUname ? { username: rawUname } : {}),
          ...(rawPhone ? { phoneMasked: rawPhone } : {}),
          ...(rawAv.startsWith('data:image/') ? { avatarDataUrl: rawAv } : {}),
        };
      })
      .filter((c) => c.userId !== 0);
  }

  public async hydrateMtprotoContactAvatars(
    userIds: readonly number[],
  ): Promise<Record<number, string>> {
    const cleanIds = Array.from(
      new Set(userIds.filter((id) => Number.isFinite(id) && id !== 0)),
    ).slice(0, 24);
    if (cleanIds.length === 0) {
      return {};
    }
    const raw = await this.callCommand<unknown>('hydrate_mtproto_contact_avatars', {
      userIds: cleanIds,
    });
    const out: Record<number, string> = {};
    if (isRecord(raw)) {
      for (const [k, v] of Object.entries(raw)) {
        const uid = Number(k);
        if (Number.isFinite(uid) && uid !== 0 && typeof v === 'string') {
          const trimmed = v.trim();
          if (trimmed.startsWith('data:image/')) {
            out[uid] = trimmed;
          }
        }
      }
    }
    return out;
  }

  public async blockTelegramChat(chatIdOrHandle: string): Promise<AppSnapshot> {
    await this.callCommand('update_telegram_permissions', {
      update: { addBlockedChat: chatIdOrHandle },
    });
    return this.refreshSnapshot();
  }

  public async unblockTelegramChat(chatIdOrHandle: string): Promise<AppSnapshot> {
    await this.callCommand('update_telegram_permissions', {
      update: { removeBlockedChat: chatIdOrHandle },
    });
    return this.refreshSnapshot();
  }

  public async forgetAlwaysAllowRule(ruleId: string): Promise<AppSnapshot> {
    await this.callCommand('update_telegram_permissions', {
      update: { forgetAlwaysAllowAction: ruleId },
    });
    return this.refreshSnapshot();
  }

  public async restoreTamperedPolicy(
    action: 'restore-baseline' | 'keep-reset',
  ): Promise<AppSnapshot> {
    await this.callCommand('restore_tampered_policy', { action });
    return this.refreshSnapshot();
  }

  public async clearTelegramActivityLog(): Promise<AppSnapshot> {
    await this.callCommand('clear_telegram_activity_log');
    return this.refreshSnapshot();
  }

  public async exportTelegramActivityLog(): Promise<string> {
    return this.callCommand<string>('export_telegram_activity_log');
  }

  public async getMtprotoAccountStatus(): Promise<AppSnapshot> {
    await this.callCommand('get_mtproto_account_status');
    return this.refreshSnapshot();
  }

  private async runMtprotoSessionCommand(command: string): Promise<AppSnapshot> {
    const mtproto = await this.callCommand<MtprotoAccountStatus>(command);
    const base = await this.getBaseSnapshot();
    const next = { ...base, mtproto };
    this.cachedSnapshot = next;
    return next;
  }

  public async startMtprotoQrLogin(): Promise<AppSnapshot> {
    return this.runMtprotoSessionCommand('start_mtproto_qr_login');
  }

  public async pollMtprotoQrLogin(simulateComplete = false): Promise<AppSnapshot> {
    await this.callCommand('poll_mtproto_qr_login', {
      simulateComplete: import.meta.env.MODE === 'test' ? simulateComplete : false,
    });
    return this.refreshSnapshot();
  }

  public async startMtprotoPhoneLogin(phoneNumber: string): Promise<AppSnapshot> {
    await this.callCommand('start_mtproto_phone_login', { phoneNumber });
    return this.refreshSnapshot();
  }

  public async submitMtprotoCode(code: string): Promise<AppSnapshot> {
    await this.callCommand('submit_mtproto_code', { code });
    return this.refreshSnapshot();
  }

  public async mtprotoResendCode(): Promise<AppSnapshot> {
    await this.callCommand('mtproto_resend_code');
    return this.refreshSnapshot();
  }

  public async submitMtproto2fa(password: string): Promise<AppSnapshot> {
    await this.callCommand('submit_mtproto_2fa', { password });
    return this.refreshSnapshot();
  }

  public async logoutMtproto(): Promise<AppSnapshot> {
    return this.runMtprotoSessionCommand('logout_mtproto');
  }

  public async logoutMtprotoAccount(): Promise<AppSnapshot> {
    return this.logoutMtproto();
  }

  public async setMtprotoAiToolsEnabled(enabled: boolean): Promise<AppSnapshot> {
    const res = await this.callCommand<unknown>('set_mtproto_ai_tools_enabled', { enabled });
    const refreshed = await this.refreshSnapshot();
    if (isRecord(res)) {
      const nextAiTools =
        typeof res.aiToolsEnabled === 'boolean'
          ? res.aiToolsEnabled
          : typeof res.ai_tools_enabled === 'boolean'
            ? res.ai_tools_enabled
            : enabled;
      const next: AppSnapshot = {
        ...refreshed,
        mtproto: {
          ...refreshed.mtproto,
          aiToolsEnabled: nextAiTools,
        },
      };
      this.cachedSnapshot = next;
      return next;
    }
    return refreshed;
  }

  public async setMtprotoApiOverride(
    override: { readonly apiId: string; readonly apiHash: string } | null,
  ): Promise<AppSnapshot> {
    await this.callCommand('set_mtproto_api_override', {
      apiId: override?.apiId ? override.apiId : null,
      apiHash: override?.apiHash ? override.apiHash : null,
    });
    return this.refreshSnapshot();
  }

  public async getActiveConfirmationPrompt(): Promise<RuntimeConfirmRequest | null> {
    const raw = await invoke<Record<string, unknown> | null>('get_active_confirmation_prompt');
    if (!raw || !isRecord(raw)) {
      return null;
    }
    const rawTg = raw.telegram_preview ?? raw.telegramPreview;
    const telegramPreview = isRecord(rawTg)
      ? {
          actionLabel: asString(rawTg.actionLabel ?? rawTg.action_label, 'Telegram action'),
          chatId: asNumber(rawTg.chatId ?? rawTg.chat_id, 0),
          recipientName: asString(rawTg.recipientName ?? rawTg.recipient_name, 'Telegram Chat'),
          recipientUsername:
            typeof (rawTg.recipientUsername ?? rawTg.recipient_username) === 'string'
              ? asString(rawTg.recipientUsername ?? rawTg.recipient_username)
              : null,
          recipientAvatarDataUrl:
            typeof (rawTg.recipientAvatarDataUrl ?? rawTg.recipient_avatar_data_url) === 'string'
              ? asString(rawTg.recipientAvatarDataUrl ?? rawTg.recipient_avatar_data_url)
              : null,
          messageText:
            typeof (rawTg.messageText ?? rawTg.message_text) === 'string'
              ? asString(rawTg.messageText ?? rawTg.message_text)
              : null,
        }
      : null;
    return {
      id: asString(raw.token_hex ?? raw.id),
      title: asString(raw.title),
      toolLabel: asString(raw.action ?? raw.toolLabel),
      callerOrigin: 'Agent',
      detailBody: asString(raw.detail_payload ?? raw.detailBody),
      allowRememberCheckbox: asBoolean(raw.remember_supported ?? raw.allowRememberCheckbox, true),
      dualChannelActive: asBoolean(raw.allow_remote_channel ?? raw.dualChannelActive, false),
      botWinnerState: 'active',
      winnerOutcome: 'pending',
      botTokenHex: asString(raw.token_hex ?? raw.botTokenHex),
      telegramPreview,
    };
  }

  public async resolveConfirmation(
    channel: 'desktop' | 'bot',
    outcome: 'approved' | 'declined',
    remember?: boolean,
    explicitTokenHex?: string,
  ): Promise<AppSnapshot> {
    const base = await this.getBaseSnapshot();
    const tokenHex =
      (explicitTokenHex && explicitTokenHex.trim().length > 0 ? explicitTokenHex.trim() : '') ||
      base.activeConfirmation.botTokenHex ||
      base.activeConfirmation.id;
    const rustOutcome =
      outcome === 'approved'
        ? remember
          ? 'AlwaysApprove'
          : 'ApproveOnce'
        : remember
          ? 'NeverAllow'
          : 'DeclineOnce';
    await this.callCommand('resolve_confirmation', {
      input: {
        tokenHex,
        outcome: rustOutcome,
        channel: channel === 'bot' ? 'RemoteBot' : 'DesktopAlert',
        keyTrigger: null,
      },
    });
    return this.refreshSnapshot();
  }

  public async getActiveReplyToast(): Promise<ReplyToastPayload | null> {
    const raw = await invoke<Record<string, unknown> | null>('get_active_reply_toast');
    if (!raw || !isRecord(raw)) return null;
    const conversationId = asString(raw.conversationId ?? raw.conversation_id);
    if (!conversationId) return null;
    return {
      conversationId,
      title: asString(raw.title, 'Dictator'),
      preview: asString(raw.preview),
      model: typeof raw.model === 'string' ? raw.model : null,
      timestampMs: asNumber(raw.timestampMs ?? raw.timestamp_ms, Date.now()),
    };
  }

  public async dismissReplyToast(): Promise<void> {
    await this.callCommand('dismiss_reply_toast');
  }

  public async openChatFromReplyToast(conversationId: string): Promise<void> {
    await this.callCommand('open_chat_from_reply_toast', { conversationId });
  }

  public async resetConfirmationRace(): Promise<AppSnapshot> {
    await this.getActiveConfirmationPrompt().catch(() => null);
    return this.refreshSnapshot();
  }

  public async updateHostScriptRule(
    scriptId: HostScriptPolicyItem['id'],
    decision: PolicyRuleDecision,
  ): Promise<AppSnapshot> {
    await this.callCommand('update_host_script_rule', { scriptKind: scriptId, decision });
    return this.refreshSnapshot();
  }

  public async setHostDesktopPrefs(patch: {
    scriptsMasterEnabled?: boolean;
  }): Promise<AppSnapshot> {
    await this.callCommand('set_host_desktop_prefs', {
      scriptsEnabled: patch.scriptsMasterEnabled ?? null,
    });
    return this.refreshSnapshot();
  }

  public async forgetRememberedAnswer(id: string): Promise<AppSnapshot> {
    await this.callCommand('forget_remembered_answer', { id });
    return this.refreshSnapshot();
  }

  public async saveSecret(name: string, value: string, exportToVm: boolean): Promise<AppSnapshot> {
    await this.callCommand('save_secret', { name, value, exportToVm });
    return this.refreshSnapshot();
  }

  public async deleteSecret(name: string): Promise<AppSnapshot> {
    await this.callCommand('delete_secret', { name });
    return this.refreshSnapshot();
  }

  public async respondSecretRequest(
    requestId: string,
    value: string | null,
    opts?: { name?: string; exportToVm?: boolean },
  ): Promise<AppSnapshot> {
    await this.callCommand('respond_secret_request', {
      requestId,
      value,
      decline: value === null,
      nameOverride: opts?.name ?? null,
      exportToVm: opts?.exportToVm ?? null,
    });
    return this.refreshSnapshot();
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
    await this.callCommand('install_plugin', { slug: addonId });
    return this.refreshSnapshot();
  }

  public async removePlugin(addonId: string): Promise<AppSnapshot> {
    await this.callCommand('remove_plugin', { slug: addonId });
    return this.refreshSnapshot();
  }

  public async cancelPluginInstall(): Promise<AppSnapshot> {
    const base = await this.getBaseSnapshot();
    const slug = base.plugins.activeInstall?.addonId ?? '';
    if (slug) {
      await this.callCommand('remove_plugin', { slug });
    }
    return this.refreshSnapshot();
  }

  public async retryFailedPlugin(addonId: string): Promise<AppSnapshot> {
    await this.callCommand('install_plugin', { slug: addonId });
    return this.refreshSnapshot();
  }

  public async connectVmService(serviceId: string): Promise<AppSnapshot> {
    await this.callCommand('install_plugin', { slug: serviceId });
    return this.refreshSnapshot();
  }

  public async disconnectVmService(serviceId: string): Promise<AppSnapshot> {
    await this.callCommand('remove_plugin', { slug: serviceId });
    return this.refreshSnapshot();
  }

  public async importMcpServer(spec: string | McpServerFormInput): Promise<AppSnapshot> {
    const parsed = parseMcpImportSpec(spec);
    await this.callCommand('install_mcp_server', { input: parsed });
    return this.refreshSnapshot();
  }

  public async testMcpServer(spec: string | McpServerFormInput): Promise<McpServerTestResult> {
    const parsed = parseMcpImportSpec(spec);
    return this.callCommand<McpServerTestResult>('test_mcp_server', { input: parsed });
  }

  public async removeMcpServer(id: string): Promise<AppSnapshot> {
    await this.callCommand('remove_mcp_server', { id });
    return this.refreshSnapshot();
  }

  public async connectHostMcpPreset(serverId: string): Promise<AppSnapshot> {
    await this.callCommand('install_mcp_server', {
      input: {
        id: serverId,
        command: serverId,
        args: [],
        declaredSecrets: [],
      },
    });
    return this.refreshSnapshot();
  }

  public async disconnectHostMcpPreset(serverId: string): Promise<AppSnapshot> {
    await this.callCommand('remove_mcp_server', { id: serverId });
    return this.refreshSnapshot();
  }

  public async updateMcpToolRule(
    serverId: string,
    ruleId: string,
    decision: PolicyRuleDecision,
  ): Promise<AppSnapshot> {
    await this.callCommand('update_mcp_tool_rule', {
      serverId,
      toolName: ruleId,
      decision,
    });
    return this.refreshSnapshot();
  }

  public async addMemory(kind: MemoryKind, content: string): Promise<AppSnapshot> {
    await this.callCommand('add_memory', { kind, text: content });
    return this.refreshSnapshot();
  }

  public async forgetMemory(memoryId: string): Promise<AppSnapshot> {
    await this.callCommand('forget_memory', { id: Number(memoryId) });
    return this.refreshSnapshot();
  }

  public async queryDeepMemory(query: string): Promise<AppSnapshot> {
    const res = await this.callCommand<unknown>('query_deep_memory', { query });
    const refreshed = await this.refreshSnapshot();
    if (isRecord(res)) {
      const next: AppSnapshot = {
        ...refreshed,
        memory: {
          ...refreshed.memory,
          lastRecallQuery: asString(res.query, query),
          lastRecallAnswer: asString(res.answer, ''),
        },
      };
      this.cachedSnapshot = next;
      return next;
    }
    return refreshed;
  }

  public async setMemoryPrefs(patch: {
    deepMemoryEnabled?: boolean;
    learnFromMessagingUsage?: boolean;
    runDailyReview?: boolean;
  }): Promise<AppSnapshot> {
    await this.callCommand('set_memory_prefs', {
      prefs: {
        deepMemoryEnabled: patch.deepMemoryEnabled,
        learnFromUsage: patch.learnFromMessagingUsage,
        run_daily_review: patch.runDailyReview,
      },
    });
    return this.refreshSnapshot();
  }

  public async clearAllMemories(): Promise<AppSnapshot> {
    await this.callCommand('clear_all_memories');
    return this.refreshSnapshot();
  }

  public async updateDictationConfig(
    patch: Partial<AppSnapshot['dictation']>,
  ): Promise<AppSnapshot> {
    const update: Record<string, unknown> = {};
    if (patch.enabled !== undefined) update.enabled = patch.enabled;
    if (patch.shortcutMode !== undefined) {
      update.shortcut_mode = mapShortcutModeToRust(patch.shortcutMode);
    }
    if (patch.shortcut !== undefined) {
      update.primary_shortcut = mapShortcutToRust(patch.shortcut);
    }
    if (patch.cancelKey !== undefined) {
      update.cancel_shortcut = mapCancelKeyToRust(patch.cancelKey);
    }
    if (patch.tapOrHoldEnabled !== undefined) {
      update.tap_or_hold_in_tap_mode = patch.tapOrHoldEnabled;
    }
    if (patch.speechEngine !== undefined) {
      update.engine = mapEngineToRust(patch.speechEngine);
    }
    if (patch.languagePreference !== undefined) {
      update.locale = patch.languagePreference === 'auto' ? '' : patch.languagePreference;
    }
    if (patch.whisperModel !== undefined) {
      update.whisper_model = patch.whisperModel;
    }
    if (patch.whisperLanguagePacks !== undefined) {
      update.extra_whisper_languages = [...patch.whisperLanguagePacks];
    }
    if (patch.aiCleanupEnabled !== undefined) update.ai_cleanup = patch.aiCleanupEnabled;
    if (patch.liveTypingEnabled !== undefined) update.live_typing = patch.liveTypingEnabled;
    if (patch.restoreClipboard !== undefined) update.restore_clipboard = patch.restoreClipboard;
    if (patch.copyOnlyMode !== undefined) update.copy_only = patch.copyOnlyMode;
    if (patch.avoidBluetoothMic !== undefined) update.avoid_bluetooth = patch.avoidBluetoothMic;
    if (patch.micWarmMode !== undefined) {
      update.release_mic_when_idle = patch.micWarmMode === 'cold';
    }
    if (patch.inputDeviceId !== undefined) {
      update.preferred_mic_uid = patch.inputDeviceId;
      update.input_device_id = patch.inputDeviceId;
    }
    if (patch.muteOtherAudio !== undefined) update.mute_other_audio = patch.muteOtherAudio;
    if (patch.soundEffectsEnabled !== undefined) update.sound_effects = patch.soundEffectsEnabled;
    if (patch.soundVolume !== undefined) update.sound_volume = patch.soundVolume / 100;
    if (patch.hudSnapPosition !== undefined) {
      update.hud_snap_position = patch.hudSnapPosition;
      if (patch.hudPosition === undefined) {
        update.hud_position = patch.hudSnapPosition.startsWith('top') ? 'top' : 'bottom';
      }
    }
    if (patch.hudPosition !== undefined) {
      update.hud_position = patch.hudPosition;
    }
    if (patch.hudPlacement !== undefined) {
      update.hud_placement =
        patch.hudPlacement === 'inside-bar' ? 'inside_top_bar' : 'below_top_bar';
      if (patch.hudPlacement === 'bottom') update.hud_position = 'bottom';
      if (patch.hudPlacement === 'hidden') update.hud_position = 'hidden';
    }
    if (patch.processingStyle !== undefined) {
      update.processing_style = patch.processingStyle.toLowerCase();
    }
    if (patch.voiceShortcutTarget !== undefined) {
      update.voice_shortcut_target = patch.voiceShortcutTarget;
    }
    await this.callCommand('update_dictation_config', { update });
    if (patch.enabled !== undefined) {
      this.localActiveStates = {
        ...this.localActiveStates,
        'screen-dictation': patch.enabled ? 'ready' : 'disabled',
      };
    }
    return this.refreshSnapshot();
  }

  public async advanceOnboarding(step: OnboardingStep): Promise<AppSnapshot> {
    await this.callCommand('advance_onboarding', {
      step: mapOnboardingStepToRust(step),
      complete: step === 'step5',
    });
    this.localActiveStates = {
      ...this.localActiveStates,
      'screen-onboarding': step,
      ...(step === 'step5' ? { 'screen-dictation': 'ready' as const } : {}),
    };
    return this.refreshSnapshot();
  }

  public async listAudioDevices(): Promise<
    readonly {
      readonly uid: string;
      readonly name: string;
      readonly transport: string;
      readonly isDefault: boolean;
    }[]
  > {
    const raw = await this.callCommand<unknown>('list_audio_devices');
    if (!Array.isArray(raw)) {
      return [];
    }
    return raw.filter(isRecord).map((item) => ({
      uid: asString(item.uid),
      name: asString(item.name, 'Audio Input'),
      transport: asString(item.transport, 'Built-in'),
      isDefault: asBoolean(item.isDefault ?? item.is_default, false),
    }));
  }

  public async startLiveDictation(
    deviceUid?: string | null,
    insertText?: boolean,
    suppressHud?: boolean,
  ): Promise<AppSnapshot> {
    await this.callCommand('start_live_dictation', {
      deviceUid: deviceUid ?? null,
      insertText: insertText ?? null,
      suppressHud: suppressHud ?? null,
    });
    return this.refreshSnapshot();
  }

  public async stopLiveDictation(insertText?: boolean): Promise<{
    readonly ok: boolean;
    readonly transcript: string | null;
    readonly durationMs: number;
    readonly source: string;
    readonly statusMessage: string;
    readonly peakDbfs?: number;
  }> {
    const raw = await this.callCommand<unknown>('stop_live_dictation', {
      insertText: insertText ?? null,
    });
    void this.refreshSnapshot().catch(() => undefined);
    if (!isRecord(raw)) {
      return {
        ok: false,
        transcript: null,
        durationMs: 0,
        source: 'none',
        statusMessage: 'No audio captured.',
      };
    }
    return {
      ok: asBoolean(raw.ok, false),
      transcript:
        typeof raw.transcript === 'string'
          ? raw.transcript
          : null,
      durationMs: asNumber(raw.durationMs ?? raw.duration_ms, 0),
      source: asString(raw.source, 'none'),
      statusMessage: asString(raw.statusMessage ?? raw.status_message, ''),
      peakDbfs:
        typeof raw.peakDbfs === 'number'
          ? raw.peakDbfs
          : typeof raw.peak_dbfs === 'number'
            ? raw.peak_dbfs
            : undefined,
    };
  }

  public async cancelLiveDictation(): Promise<AppSnapshot> {
    await this.callCommand('cancel_live_dictation');
    return this.refreshSnapshot();
  }

  public async playSoundCue(cue: SoundCueId): Promise<void> {
    await this.callCommand('play_sound_cue', { cue });
  }

  public async openMainFromTray(targetScreen?: ScreenId): Promise<void> {
    if (targetScreen) {
      this.localActiveScreen = targetScreen;
    }
    await this.callCommand('open_main_from_tray', {
      section: targetScreen ?? null,
    });
  }

  public async getDictationShortcutStatus(): Promise<DictationShortcutStatus> {
    const raw = await this.callCommand<unknown>('get_dictation_shortcut_status');
    if (!isRecord(raw)) {
      return {
        backend: 'in_app',
        active: false,
        manualSnippet: '',
        detail: '',
      };
    }
    const rawBackend = asString(raw.backend, 'in_app').toLowerCase();
    const backend: DictationShortcutStatus['backend'] =
      rawBackend === 'system'
        ? 'system'
        : rawBackend === 'portal'
          ? 'portal'
          : rawBackend === 'in_app'
            ? 'in_app'
            : asBoolean(raw.active, false)
              ? 'system'
              : 'in_app';
    const snippet = asString(raw.manualSnippet ?? raw.manual_snippet, '');
    return {
      backend,
      active: asBoolean(raw.active, false),
      manualSnippet: snippet,
      detail: asString(raw.detail, ''),
    };
  }

  public async bindDictationShortcut(): Promise<DictationShortcutStatus> {
    const raw = await this.callCommand<unknown>('bind_dictation_shortcut');
    if (!isRecord(raw)) {
      return this.getDictationShortcutStatus();
    }
    const rawBackend = asString(raw.backend, 'in_app').toLowerCase();
    const backend: DictationShortcutStatus['backend'] =
      rawBackend === 'system'
        ? 'system'
        : rawBackend === 'portal'
          ? 'portal'
          : rawBackend === 'in_app'
            ? 'in_app'
            : asBoolean(raw.active, false)
              ? 'system'
              : 'in_app';
    const snippet = asString(raw.manualSnippet ?? raw.manual_snippet, '');
    return {
      backend,
      active: asBoolean(raw.active, false),
      manualSnippet: snippet,
      detail: asString(raw.detail, ''),
    };
  }

  public async previewDictationHud(): Promise<void> {
    await this.callCommand('preview_dictation_hud');
  }

  public async startMicMonitor(deviceUid?: string | null): Promise<void> {
    await this.callCommand('start_mic_monitor', {
      deviceUid: deviceUid ?? null,
    });
  }

  public async stopMicMonitor(): Promise<void> {
    await this.callCommand('stop_mic_monitor');
  }

  public async getMicLevelSnapshot(): Promise<{
    readonly level: number;
    readonly peak: number;
    readonly dbfs: number;
    readonly speaking: boolean;
    readonly device: string;
  } | null> {
    const raw = await this.callCommand<unknown>('get_mic_level_snapshot');
    if (!isRecord(raw)) {
      return null;
    }
    return {
      level: asNumber(raw.level, 0),
      peak: asNumber(raw.peak, 0),
      dbfs: asNumber(raw.dbfs, -96),
      speaking: asBoolean(raw.speaking, false),
      device: asString(raw.device, ''),
    };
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
    let unlisten: UnlistenFn | null = null;
    let disposed = false;

    void listen<unknown>('dictator-liberated://mic-level', (evt) => {
      if (disposed || !isRecord(evt.payload)) {
        return;
      }
      const p = evt.payload;
      handler({
        level: asNumber(p.level, 0),
        peak: asNumber(p.peak, 0),
        dbfs: asNumber(p.dbfs, -96),
        speaking: asBoolean(p.speaking, false),
        device: asString(p.device, ''),
      });
    })
      .then((fn) => {
        if (disposed) {
          fn();
        } else {
          unlisten = fn;
        }
      })
      .catch(() => undefined);

    return () => {
      disposed = true;
      if (unlisten) {
        unlisten();
      }
    };
  }

  private normalizeHermesConversationSummary(raw: unknown): HermesConversationSummary {
    const rec = isRecord(raw) ? raw : {};
    const rawChan = asString(rec.channel, 'desktop').toLowerCase();
    const channel: HermesConversationChannel = rawChan === 'telegram' ? 'telegram' : 'desktop';
    const createdAtIso = asString(rec.createdAtIso ?? rec.created_at_iso, '');
    const updatedAtIso = asString(rec.updatedAtIso ?? rec.updated_at_iso, '');
    const parsedCreatedMs = createdAtIso ? Date.parse(createdAtIso) : NaN;
    const parsedUpdatedMs = updatedAtIso ? Date.parse(updatedAtIso) : NaN;
    const nowMs = Date.now();
    const createdAtMs = asNumber(
      rec.createdAtMs ?? rec.created_at_ms,
      Number.isFinite(parsedCreatedMs) ? parsedCreatedMs : nowMs,
    );
    const updatedAtMs = asNumber(
      rec.updatedAtMs ?? rec.updated_at_ms,
      Number.isFinite(parsedUpdatedMs) ? parsedUpdatedMs : createdAtMs,
    );
    const preview = rec.lastMessagePreview ?? rec.last_message_preview;
    const model = rec.model;
    const providerId = rec.providerId ?? rec.provider_id;
    const titleAutoGenerated = rec.titleAutoGenerated ?? rec.title_auto_generated;
    const contextUsage = normalizeContextUsage(rec.contextUsage ?? rec.context_usage);
    const rawWorkingDir = rec.workingDir ?? rec.working_dir;
    const workingDir =
      typeof rawWorkingDir === 'string' && rawWorkingDir.trim().length > 0
        ? rawWorkingDir.trim()
        : null;
    const rawPeerChatId = rec.peerChatId ?? rec.peer_chat_id;
    const peerChatId =
      typeof rawPeerChatId === 'number' && Number.isFinite(rawPeerChatId)
        ? rawPeerChatId
        : null;
    const rawPeerDisplayName = rec.peerDisplayName ?? rec.peer_display_name;
    const peerDisplayName =
      typeof rawPeerDisplayName === 'string' && rawPeerDisplayName.trim().length > 0
        ? rawPeerDisplayName.trim()
        : null;
    const rawPeerUsername = rec.peerUsername ?? rec.peer_username;
    const peerUsername =
      typeof rawPeerUsername === 'string' && rawPeerUsername.trim().length > 0
        ? rawPeerUsername.trim()
        : null;
    const rawPeerAvatar = rec.peerAvatarDataUrl ?? rec.peer_avatar_data_url;
    const peerAvatarDataUrl =
      typeof rawPeerAvatar === 'string' && rawPeerAvatar.trim().startsWith('data:image/')
        ? rawPeerAvatar.trim()
        : null;
    const rawBotUsername = rec.botUsername ?? rec.bot_username;
    const botUsername =
      typeof rawBotUsername === 'string' && rawBotUsername.trim().length > 0
        ? rawBotUsername.trim()
        : null;
    const rawBotAvatar = rec.botAvatarDataUrl ?? rec.bot_avatar_data_url;
    const botAvatarDataUrl =
      typeof rawBotAvatar === 'string' && rawBotAvatar.trim().startsWith('data:image/')
        ? rawBotAvatar.trim()
        : null;
    const rawPeerIsGroup = rec.peerIsGroup ?? rec.peer_is_group;
    const peerIsGroup = typeof rawPeerIsGroup === 'boolean' ? rawPeerIsGroup : undefined;
    return {
      id: asString(rec.id),
      title: asString(rec.title, 'New conversation'),
      channel,
      createdAtMs,
      updatedAtMs,
      messageCount: asNumber(rec.messageCount ?? rec.message_count, 0),
      lastMessagePreview: typeof preview === 'string' ? preview : '',
      model: typeof model === 'string' ? model : null,
      providerId: typeof providerId === 'string' ? providerId : null,
      ...(typeof titleAutoGenerated === 'boolean' ? { titleAutoGenerated } : {}),
      ...(contextUsage ? { contextUsage } : {}),
      ...(workingDir ? { workingDir } : {}),
      ...(peerChatId !== null ? { peerChatId } : {}),
      ...(peerDisplayName ? { peerDisplayName } : {}),
      ...(peerUsername ? { peerUsername } : {}),
      ...(peerAvatarDataUrl ? { peerAvatarDataUrl } : {}),
      ...(botUsername ? { botUsername } : {}),
      ...(botAvatarDataUrl ? { botAvatarDataUrl } : {}),
      ...(peerIsGroup !== undefined ? { peerIsGroup } : {}),
    };
  }

  private normalizeHermesChatMessage(raw: unknown): HermesChatMessage {
    const rec = isRecord(raw) ? raw : {};
    const rawRole = asString(rec.role, 'assistant').toLowerCase();
    const role: HermesChatMessage['role'] =
      rawRole === 'user' ? 'user' : rawRole === 'system' ? 'system' : 'assistant';
    const rawStatus = asString(rec.status, 'complete').toLowerCase();
    const status: HermesChatMessage['status'] =
      rawStatus === 'streaming'
        ? 'streaming'
        : rawStatus === 'cancelled'
          ? 'cancelled'
          : rawStatus === 'error'
            ? 'error'
            : 'complete';
    const createdAtIso = asString(rec.createdAtIso ?? rec.created_at_iso, '');
    const parsedMs = createdAtIso ? Date.parse(createdAtIso) : NaN;
    const createdAtMs = asNumber(
      rec.createdAtMs ?? rec.created_at_ms,
      Number.isFinite(parsedMs) ? parsedMs : Date.now(),
    );
    const attachments = Array.isArray(rec.attachments)
      ? rec.attachments
          .map((a) => normalizeAttachmentSummary(a))
          .filter((a): a is HermesChatAttachmentSummary => a !== null)
      : undefined;
    const rawTools = rec.toolInvocations ?? rec.tool_invocations;
    const toolInvocations = Array.isArray(rawTools)
      ? rawTools
          .map((t) => normalizeToolInvocation(t))
          .filter((t): t is HermesToolInvocation => t !== null)
      : undefined;
    const rawReasoning = rec.reasoning;
    const reasoning = typeof rawReasoning === 'string' && rawReasoning.trim().length > 0 ? rawReasoning : null;
    const rawThinkMs = rec.thinkingDurationMs ?? rec.thinking_duration_ms;
    const thinkingDurationMs =
      typeof rawThinkMs === 'number' && Number.isFinite(rawThinkMs) && rawThinkMs >= 0
        ? rawThinkMs
        : null;
    const rawSenderName = rec.senderName ?? rec.sender_name;
    const senderName =
      typeof rawSenderName === 'string' && rawSenderName.trim().length > 0
        ? rawSenderName.trim()
        : null;
    const rawSenderUsername = rec.senderUsername ?? rec.sender_username;
    const senderUsername =
      typeof rawSenderUsername === 'string' && rawSenderUsername.trim().length > 0
        ? rawSenderUsername.trim()
        : null;
    const rawSenderAvatar = rec.senderAvatarDataUrl ?? rec.sender_avatar_data_url;
    const senderAvatarDataUrl =
      typeof rawSenderAvatar === 'string' && rawSenderAvatar.trim().startsWith('data:image/')
        ? rawSenderAvatar.trim()
        : null;
    const rawSenderIsExternal = rec.senderIsExternal ?? rec.sender_is_external;
    const senderIsExternal =
      typeof rawSenderIsExternal === 'boolean' ? rawSenderIsExternal : undefined;
    return {
      id: asString(rec.id),
      role,
      content: asString(rec.content),
      createdAtMs,
      model: typeof rec.model === 'string' ? rec.model : null,
      status,
      error: typeof rec.error === 'string' ? rec.error : null,
      ...(attachments && attachments.length > 0 ? { attachments } : {}),
      ...(toolInvocations && toolInvocations.length > 0 ? { toolInvocations } : {}),
      ...(reasoning !== null ? { reasoning } : {}),
      ...(thinkingDurationMs !== null ? { thinkingDurationMs } : {}),
      ...(senderName ? { senderName } : {}),
      ...(senderUsername ? { senderUsername } : {}),
      ...(senderAvatarDataUrl ? { senderAvatarDataUrl } : {}),
      ...(senderIsExternal !== undefined ? { senderIsExternal } : {}),
    };
  }

  private normalizeHermesConversationDetail(raw: unknown): HermesConversationDetail {
    const rec = isRecord(raw) ? raw : {};
    const convRaw = rec.summary ?? rec.conversation ?? rec;
    const summary = this.normalizeHermesConversationSummary(convRaw);
    const messages = Array.isArray(rec.messages)
      ? rec.messages.map((m) => this.normalizeHermesChatMessage(m))
      : [];
    return {
      summary,
      messages,
      ...(rec.queued === true ? { queued: true } : {}),
    };
  }

  private normalizeQueuedChatMessage(raw: unknown): HermesQueuedMessage | null {
    if (!isRecord(raw)) {
      return null;
    }
    const id = asString(raw.id);
    const conversationId = asString(raw.conversationId ?? raw.conversation_id);
    if (!id || !conversationId) {
      return null;
    }
    const rawSource = asString(raw.source, 'chat').toLowerCase();
    return {
      id,
      conversationId,
      prompt: asString(raw.prompt),
      attachmentCount: asNumber(raw.attachmentCount ?? raw.attachment_count, 0),
      source: rawSource === 'voice' ? 'voice' : 'chat',
      createdAtMs: asNumber(raw.createdAtMs ?? raw.created_at_ms, Date.now()),
    };
  }

  public async hermesListConversations(): Promise<readonly HermesConversationSummary[]> {
    const raw = await this.callCommand<unknown>('hermes_list_conversations');
    if (!Array.isArray(raw)) {
      return [];
    }
    return raw.map((item) => this.normalizeHermesConversationSummary(item));
  }

  public async hermesGetConversation(conversationId: string): Promise<HermesConversationDetail> {
    const raw = await this.callCommand<unknown>('hermes_get_conversation', {
      conversationId,
    });
    return this.normalizeHermesConversationDetail(raw);
  }

  public async hermesCreateConversation(
    title?: string | null,
    channel?: HermesConversationChannel,
    options?: { readonly model?: string | null; readonly providerId?: string | null },
  ): Promise<HermesConversationDetail> {
    const raw = await this.callCommand<unknown>('hermes_create_conversation', {
      title: title ?? null,
      channel: channel ?? null,
      ...(options?.model !== undefined ? { model: options.model } : {}),
      ...(options?.providerId !== undefined ? { providerId: options.providerId } : {}),
    });
    return this.normalizeHermesConversationDetail(raw);
  }

  public async hermesSendMessage(
    conversationId: string | null,
    content: string,
    attachments?: readonly HermesChatAttachmentInput[],
    options?: { readonly model?: string | null; readonly providerId?: string | null },
  ): Promise<HermesConversationDetail> {
    const raw = await this.callCommand<unknown>('hermes_send_message', {
      conversationId,
      prompt: content,
      attachments: attachments ?? [],
      ...(options?.model !== undefined ? { model: options.model } : {}),
      ...(options?.providerId !== undefined ? { providerId: options.providerId } : {}),
    });
    return this.normalizeHermesConversationDetail(raw);
  }

  public async hermesSetConversationModel(
    conversationId: string,
    providerId: string,
    model: string,
  ): Promise<HermesConversationSummary> {
    const raw = await this.callCommand<unknown>('hermes_set_conversation_model', {
      conversationId,
      providerId,
      model,
    });
    return this.normalizeHermesConversationSummary(raw);
  }

  public async hermesReadDroppedAttachments(
    paths: readonly string[],
  ): Promise<readonly HermesChatAttachmentInput[]> {
    const raw = await this.callCommand<unknown>('hermes_read_dropped_attachments', { paths });
    if (!Array.isArray(raw)) {
      return [];
    }
    return raw.filter(isRecord).map((rec, idx) => {
      const kind: 'image' | 'file' = rec.kind === 'image' ? 'image' : 'file';
      const base64Data = rec.base64Data ?? rec.base64_data;
      const textContent = rec.textContent ?? rec.text_content;
      const previewDataUrl = rec.previewDataUrl ?? rec.preview_data_url;
      return {
        id: asString(rec.id, `att-drop-${Date.now()}-${idx}`),
        name: asString(rec.name, 'attachment'),
        mimeType: asString(rec.mimeType ?? rec.mime_type, 'application/octet-stream'),
        sizeBytes: asNumber(rec.sizeBytes ?? rec.size_bytes, 0),
        kind,
        ...(typeof base64Data === 'string' ? { base64Data } : {}),
        ...(typeof textContent === 'string' ? { textContent } : {}),
        ...(typeof previewDataUrl === 'string' ? { previewDataUrl } : {}),
      };
    });
  }

  public async hermesCancelMessage(conversationId: string): Promise<void> {
    await this.callCommand('hermes_cancel_message', { conversationId });
  }

  public async hermesRenameConversation(
    conversationId: string,
    title: string,
  ): Promise<HermesConversationSummary> {
    const raw = await this.callCommand<unknown>('hermes_rename_conversation', {
      conversationId,
      title,
    });
    return this.normalizeHermesConversationSummary(raw);
  }

  public async hermesSetConversationWorkdir(
    conversationId: string,
    workingDir: string | null,
  ): Promise<HermesConversationSummary> {
    const raw = await this.callCommand<unknown>('hermes_set_conversation_workdir', {
      conversationId,
      workingDir,
    });
    return this.normalizeHermesConversationSummary(raw);
  }

  public async hermesDeleteConversation(conversationId: string): Promise<void> {
    await this.callCommand('hermes_delete_conversation', { conversationId });
  }

  public async hermesGenerateConversationTitle(
    conversationId: string,
  ): Promise<HermesConversationSummary> {
    const raw = await this.callCommand<unknown>('hermes_generate_conversation_title', {
      conversationId,
    });
    return this.normalizeHermesConversationSummary(raw);
  }

  public async hermesListSlashCommands(): Promise<readonly SlashCommandDescriptor[]> {
    const raw = await this.callCommand<unknown>('hermes_list_slash_commands');
    if (!Array.isArray(raw)) {
      return [];
    }
    return raw
      .filter(isRecord)
      .map((item) => {
        const rawCat = asString(item.category, 'hermes').toLowerCase();
        const category: SlashCommandDescriptor['category'] =
          rawCat === 'harness' ? 'harness' : rawCat === 'plugin' ? 'plugin' : 'hermes';
        const usageHint = item.usageHint ?? item.usage_hint;
        return {
          command: asString(item.command).replace(/^\/+/, ''),
          description: asString(item.description),
          usageHint: typeof usageHint === 'string' ? usageHint : null,
          category,
          fromPlugin: asBoolean(item.fromPlugin ?? item.from_plugin, category === 'plugin'),
          localOnly: asBoolean(item.localOnly ?? item.local_only, false),
        };
      })
      .filter((c) => c.command.length > 0);
  }

  public async hermesExecuteSlashCommand(
    conversationId: string | null,
    input: string,
  ): Promise<SlashCommandExecutionResult> {
    const raw = await this.callCommand<unknown>('hermes_execute_slash_command', {
      conversationId,
      input,
    });
    const rec = isRecord(raw) ? raw : {};
    const rawAction = rec.action;
    const action: SlashCommandExecutionResult['action'] =
      rawAction === 'new_chat' ||
      rawAction === 'clear_chat' ||
      rawAction === 'model_updated' ||
      rawAction === 'title_updated' ||
      rawAction === 'reply' ||
      rawAction === 'forward_to_agent'
        ? rawAction
        : null;
    const replyText = rec.replyText ?? rec.reply_text;
    const rawConv = rec.conversation;
    return {
      handled: asBoolean(rec.handled, false),
      localOnly: asBoolean(rec.localOnly ?? rec.local_only, false),
      action,
      replyText: typeof replyText === 'string' ? replyText : null,
      conversation: isRecord(rawConv) ? this.normalizeHermesConversationDetail(rawConv) : null,
      error: typeof rec.error === 'string' ? rec.error : null,
    };
  }

  public onChatStream(listener: (event: HermesChatStreamEvent) => void): () => void {
    let unlisten: UnlistenFn | null = null;
    let disposed = false;

    void listen<unknown>('dictator-liberated://chat-stream', (evt) => {
      if (disposed) {
        return;
      }
      const normalized = normalizeChatStreamEvent(evt.payload);
      if (normalized) {
        listener(normalized);
      }
    })
      .then((fn) => {
        if (disposed) {
          fn();
        } else {
          unlisten = fn;
        }
      })
      .catch(() => undefined);

    return () => {
      disposed = true;
      if (unlisten) {
        unlisten();
      }
    };
  }

  public onChatConversationsUpdated(
    listener: (event: { readonly conversationId: string; readonly channel?: string }) => void,
  ): () => void {
    let unlisten: UnlistenFn | null = null;
    let disposed = false;

    void listen<unknown>('dictator-liberated://chat-conversations-updated', (evt) => {
      if (disposed) {
        return;
      }
      const p = isRecord(evt.payload) ? evt.payload : null;
      const conversationId = p ? asString(p.conversationId ?? p.conversation_id) : '';
      const channel = p ? asString(p.channel) : '';
      listener({ conversationId, ...(channel ? { channel } : {}) });
    })
      .then((fn) => {
        if (disposed) {
          fn();
        } else {
          unlisten = fn;
        }
      })
      .catch(() => undefined);

    return () => {
      disposed = true;
      if (unlisten) {
        unlisten();
      }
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

  public async hermesGetQueuedMessages(
    conversationId: string,
  ): Promise<readonly HermesQueuedMessage[]> {
    const raw = await this.callCommand<unknown>('hermes_get_queued_messages', {
      conversationId,
    });
    if (!Array.isArray(raw)) {
      return [];
    }
    return raw
      .map((item) => this.normalizeQueuedChatMessage(item))
      .filter((item): item is HermesQueuedMessage => item !== null);
  }

  public async hermesRemoveQueuedMessage(
    conversationId: string,
    queueId: string,
  ): Promise<readonly HermesQueuedMessage[]> {
    const raw = await this.callCommand<unknown>('hermes_remove_queued_message', {
      conversationId,
      queueId,
    });
    if (!Array.isArray(raw)) {
      return [];
    }
    return raw
      .map((item) => this.normalizeQueuedChatMessage(item))
      .filter((item): item is HermesQueuedMessage => item !== null);
  }

  public async hermesClearQueuedMessages(
    conversationId: string,
  ): Promise<readonly HermesQueuedMessage[]> {
    const raw = await this.callCommand<unknown>('hermes_clear_queued_messages', {
      conversationId,
    });
    if (!Array.isArray(raw)) {
      return [];
    }
    return raw
      .map((item) => this.normalizeQueuedChatMessage(item))
      .filter((item): item is HermesQueuedMessage => item !== null);
  }

  public async hermesDrainQueuedMessages(
    conversationId: string,
    queueId?: string | null,
  ): Promise<readonly HermesQueuedMessage[]> {
    const raw = await this.callCommand<unknown>('hermes_drain_queued_messages', {
      conversationId,
      queueId: queueId ?? null,
    });
    if (!Array.isArray(raw)) {
      return [];
    }
    return raw
      .map((item) => this.normalizeQueuedChatMessage(item))
      .filter((item): item is HermesQueuedMessage => item !== null);
  }

  public onChatQueueUpdated(
    listener: (event: HermesChatQueueUpdatedEvent) => void,
  ): () => void {
    let unlisten: UnlistenFn | null = null;
    let disposed = false;

    void listen<unknown>('dictator-liberated://chat-queue-updated', (evt) => {
      if (disposed) {
        return;
      }
      const p = isRecord(evt.payload) ? evt.payload : null;
      const conversationId = p ? asString(p.conversationId ?? p.conversation_id) : '';
      if (!conversationId) {
        return;
      }
      const rawItems = p && Array.isArray(p.items) ? p.items : [];
      const items = rawItems
        .map((item) => this.normalizeQueuedChatMessage(item))
        .filter((item): item is HermesQueuedMessage => item !== null);
      listener({ conversationId, items });
    })
      .then((fn) => {
        if (disposed) {
          fn();
        } else {
          unlisten = fn;
        }
      })
      .catch(() => undefined);

    return () => {
      disposed = true;
      if (unlisten) {
        unlisten();
      }
    };
  }

  public async grantPermission(target: PermissionTarget): Promise<AppSnapshot> {
    await this.callCommand('open_os_permission_pane', { kind: target });
    return this.refreshSnapshot();
  }

  public async repairStalePermission(): Promise<AppSnapshot> {
    await this.callCommand('repair_stale_permission', { kind: 'accessibility' });
    return this.refreshSnapshot();
  }

  public async triggerDictationTest(phase: HudPhase): Promise<AppSnapshot> {
    const hud = await this.callCommand<unknown>('trigger_dictation_test', {
      action: mapHudPhaseToAction(phase),
      text: null,
    });
    const refreshed = await this.refreshSnapshot();
    if (isRecord(hud)) {
      const next: AppSnapshot = {
        ...refreshed,
        dictation: {
          ...refreshed.dictation,
          hudPreviewPhase: mapHudPhaseFromRust(hud.phase, phase),
          hudPreviewCommitted: asString(hud.committed_text, refreshed.dictation.hudPreviewCommitted),
          hudPreviewVolatile: asString(hud.volatile_text, refreshed.dictation.hudPreviewVolatile),
        },
        activeStates: {
          ...refreshed.activeStates,
          'screen-hud': mapHudPhaseFromRust(hud.phase, phase),
        },
      };
      this.cachedSnapshot = next;
      return next;
    }
    return refreshed;
  }

  public async checkUpdates(): Promise<AppSnapshot> {
    const nextStates = { ...this.localActiveStates };
    delete nextStates['screen-updates'];
    this.localActiveStates = nextStates;
    await this.callCommand('check_updates');
    return this.refreshSnapshot();
  }

  public async installAppUpdate(): Promise<AppSnapshot> {
    const nextStates = { ...this.localActiveStates };
    delete nextStates['screen-updates'];
    this.localActiveStates = nextStates;
    await this.callCommand('install_app_update');
    return this.refreshSnapshot();
  }

  public async triggerAgentUpdate(): Promise<AppSnapshot> {
    await this.callCommand('trigger_agent_update');
    return this.refreshSnapshot();
  }

  public async setUpdatePrefs(patch: {
    nightlyAutoAgentUpdate?: boolean;
    autoInstallAppUpdates?: boolean;
  }): Promise<AppSnapshot> {
    await this.callCommand('set_update_prefs', {
      nightlyAutoAgentUpdate: patch.nightlyAutoAgentUpdate ?? null,
      autoInstallAppUpdates: patch.autoInstallAppUpdates ?? null,
      agentReleaseChannel: null,
    });
    return this.refreshSnapshot();
  }

  public async exportDiagnosticsBundle(): Promise<AppSnapshot> {
    const outPath = await this.callCommand<string>('export_diagnostics_bundle');
    const refreshed = await this.refreshSnapshot();
    const next: AppSnapshot = { ...refreshed, lastDiagnosticsExportPath: outPath };
    this.cachedSnapshot = next;
    return next;
  }

  public async setSetupLabScenario(scenario: SetupLabScenarioId): Promise<AppSnapshot> {
    await this.callCommand('set_setup_lab_scenario', { scenario });
    return this.refreshSnapshot();
  }

  public async setSetupLabSpeed(speed: 1 | 5 | 20): Promise<AppSnapshot> {
    this.localSetupLabSpeed = speed;
    return this.refreshSnapshot();
  }
}

export function createBridge(): DictatorLiberatedBridge {
  return new TauriDictatorLiberatedBridge();
}
