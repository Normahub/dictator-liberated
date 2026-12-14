import '@dictator-liberated/design-tokens/tokens.css';
import type { ThemeMode } from '@dictator-liberated/design-tokens';
import { normalizeLocale, type SupportedLocale } from '@dictator-liberated/i18n';
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { App, type DesktopWindowMode } from './App';
import {
  createMockBridge,
  createMockPreviewSnapshot,
  type AppSnapshot,
  type BridgeEventMap,
  type BridgeEventName,
  type DictatorLiberatedBridge,
  type MicLevelSample,
  type MtprotoAccountStatus,
  type PendingSecretRequest,
  type ScopedAlwaysAllowRule,
  type ScreenId,
} from './bridge';
import './styles.css';

const VALID_SCREENS: ReadonlySet<ScreenId> = new Set<ScreenId>([
  'screen-tray',
  'screen-home',
  'screen-chat',
  'screen-dictation',
  'screen-onboarding',
  'screen-hud',
  'screen-model',
  'screen-computer',
  'screen-plugins',
  'screen-memory',
  'screen-messaging',
  'screen-host-desktop',
  'screen-secrets',
  'screen-updates',
  'screen-modals',
  'screen-flows',
]);

type OobeTargetStep = 'welcome' | 'ai' | 'telegram' | 'computer' | 'finish';

interface MockPreviewRouteOverrides {
  readonly screenOverride?: ScreenId;
  readonly localeOverride?: SupportedLocale;
  readonly themeOverride: ThemeMode;
  readonly windowModeOverride?: DesktopWindowMode;
  readonly oobeStepTarget?: OobeTargetStep;
  readonly promoMode: boolean;
  readonly approvalMode: boolean;
  readonly bubbleMode: boolean;
  readonly thinkingMode: boolean;
  readonly codeMode: boolean;
  readonly initialSnapshot: AppSnapshot;
}

function buildPreviewOverrides(): MockPreviewRouteOverrides {
  const base = createMockPreviewSnapshot();
  if (typeof window === 'undefined') {
    return {
      themeOverride: 'dark',
      promoMode: false,
      approvalMode: false,
      bubbleMode: false,
      thinkingMode: false,
      codeMode: false,
      initialSnapshot: { ...base, themeMode: 'dark' },
    };
  }

  const params = new URLSearchParams(window.location.search);
  const rawLocale = params.get('locale');
  const localeOverride = rawLocale ? normalizeLocale(rawLocale) : undefined;

  const rawTheme = params.get('theme');
  const themeOverride: ThemeMode =
    rawTheme === 'light' || rawTheme === 'dark' || rawTheme === 'system'
      ? rawTheme
      : 'dark';

  const rawScreen = params.get('screen');
  const screenOverride: ScreenId | undefined =
    rawScreen && VALID_SCREENS.has(rawScreen as ScreenId)
      ? (rawScreen as ScreenId)
      : undefined;

  const rawWindow = params.get('window');
  const windowModeOverride: DesktopWindowMode | undefined =
    rawWindow === 'dictation_hud' ||
    rawWindow === 'tray_popover' ||
    rawWindow === 'permission_guide' ||
    rawWindow === 'confirm_overlay' ||
    rawWindow === 'reply_toast' ||
    rawWindow === 'vm_detached'
      ? rawWindow
      : undefined;

  if (
    windowModeOverride === 'dictation_hud' ||
    windowModeOverride === 'tray_popover' ||
    windowModeOverride === 'permission_guide' ||
    windowModeOverride === 'confirm_overlay' ||
    windowModeOverride === 'reply_toast'
  ) {
    document.documentElement.dataset.overlayWindow = 'true';
  }

  const rawOobe = params.get('oobe');
  const oobeEnabled =
    rawOobe === '1' ||
    rawOobe === 'true' ||
    rawOobe === 'welcome' ||
    rawOobe === 'ai' ||
    rawOobe === 'telegram' ||
    rawOobe === 'computer' ||
    rawOobe === 'finish';
  const oobeStepTarget: OobeTargetStep | undefined =
    rawOobe === 'welcome' ||
    rawOobe === 'ai' ||
    rawOobe === 'telegram' ||
    rawOobe === 'computer' ||
    rawOobe === 'finish'
      ? rawOobe
      : undefined;

  const setupParam = params.get('setup');
  const setupActive = setupParam === 'active';
  const setupPaused = setupParam === 'paused';
  const downloadErrorPreset = params.get('downloadError');
  const unconfigured =
    params.get('unconfigured') === '1' || params.get('auth') === 'unconfigured';
  const hudMode = params.get('hud');
  const promoMode = params.get('promo') === '1';
  const approvalMode = params.get('approval') === '1';
  const bubbleMode = params.get('bubble') === '1';
  const thinkingMode = params.get('thinking') === '1';
  const codeMode = params.get('code') === '1';
  const hideSecretCard = params.get('secretCard') === '0';

  const resolvedLocale = localeOverride ?? base.locale;
  const demoRememberedId = 'send_personal_message@chat:1000420001';
  const demoAlexRule = {
    id: 'aa-alex',
    action: 'send_personal_message',
    chatId: '1000420001',
    targetLabel: 'Alex Rivera (@alex_demo)',
    grantedIso: '2026-12-08T00:45:57.152329387+00:00',
  } as ScopedAlwaysAllowRule & { readonly chatId?: string };

  let snapshot: AppSnapshot = {
    ...base,
    locale: resolvedLocale,
    themeMode: themeOverride,
    activeScreen: screenOverride ?? (promoMode ? 'screen-home' : base.activeScreen),
    oobe: oobeEnabled
      ? { showOnLaunch: true, completed: false, skipped: false }
      : { showOnLaunch: false, completed: true, skipped: false },
    secrets: hideSecretCard
      ? base.secrets
      : {
          ...base.secrets,
          pendingRequests: [
            {
              id: 'demo-secret-normahub',
              secretName: 'api.normahub.token',
              reason:
                resolvedLocale === 'ru'
                  ? 'Токен для доступа к Norma API'
                  : 'Token for accessing Norma API',
              requestedSecondsAgo: 3,
              timeoutSeconds: 180,
            },
          ],
        },
    hostDesktop: {
      ...base.hostDesktop,
      rememberedAnswers: base.hostDesktop.rememberedAnswers.some((item) => item.id === demoRememberedId)
        ? base.hostDesktop.rememberedAnswers
        : [
            {
              id: demoRememberedId,
              decision: 'always-allow',
              actionTitle: demoRememberedId,
              scopeLabel: 'chat:1000420001',
              savedIso: '2026-12-08T00:45:57.152329387+00:00',
            },
            ...base.hostDesktop.rememberedAnswers,
          ],
    },
    telegramPolicy: {
      ...base.telegramPolicy,
      alwaysAllowedRules: base.telegramPolicy.alwaysAllowedRules.some((r) => r.id === 'aa-alex')
        ? base.telegramPolicy.alwaysAllowedRules
        : [demoAlexRule, ...base.telegramPolicy.alwaysAllowedRules],
      autoResponder: {
        enabled: true,
        contacts: [
          {
            userId: 1000420001,
            displayName: 'Alex Rivera',
            username: '@alex_demo',
            avatarDataUrl:
              'data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCA2NCA2NCI+PGRlZnM+PGxpbmVhckdyYWRpZW50IGlkPSJnIiB4MT0iMCIgeTE9IjAiIHgyPSIxIiB5Mj0iMSI+PHN0b3Agb2Zmc2V0PSIwJSIgc3RvcC1jb2xvcj0iIzM4YmRmOCIvPjxzdG9wIG9mZnNldD0iMTAwJSIgc3RvcC1jb2xvcj0iIzYzNjZmMSIvPjwvbGluZWFyR3JhZGllbnQ+PC9kZWZzPjxyZWN0IHdpZHRoPSI2NCIgaGVpZ2h0PSI2NCIgcng9IjMyIiBmaWxsPSJ1cmwoI2cpIi8+PGNpcmNsZSBjeD0iMzIiIGN5PSIyNCIgcj0iMTEiIGZpbGw9IiNmZmYiIGZpbGwtb3BhY2l0eT0iMC45MiIvPjxwYXRoIGQ9Ik0xNCA1NGMwLTEwIDgtMTcgMTgtMTdzMTggNyAxOCAxNyIgZmlsbD0iI2ZmZiIgZmlsbC1vcGFjaXR5PSIwLjkyIi8+PC9zdmc+',
            enabled: true,
            permissions: {
              allowReply: true,
              allowSendFiles: true,
              allowCreateNotes: true,
              allowReadThisChat: false,
              allowWebSearch: true,
              allowCodeExecution: true,
              allowBrowser: false,
              allowMediaTools: false,
              allowHostNotifications: false,
              allowReadCalendar: false,
              allowMemoryRead: false,
            },
            customInstructions:
              resolvedLocale === 'ru'
                ? 'Если я не у компьютера — вежливо ответь и оставь мне заметку.'
                : 'If I am away, reply politely and leave a note for me.',
          },
        ],
      },
    },
  };

  if (promoMode) {
    snapshot = {
      ...snapshot,
      oobe: oobeEnabled
        ? { showOnLaunch: true, completed: false, skipped: false }
        : { showOnLaunch: false, completed: true, skipped: false },
      vm: {
        ...snapshot.vm,
        phase: 'Ready',
        ...(downloadErrorPreset ? {} : { desktopInstalled: true }),
      },
      ...(downloadErrorPreset
        ? {}
        : {
            provisioning: {
              ...snapshot.provisioning,
              active: false,
              paused: false,
              lastError: null,
            },
            dictation: {
              ...snapshot.dictation,
              whisperInstalled: true,
            },
            plugins: {
              ...snapshot.plugins,
              activeInstall: null,
              vmAddons: snapshot.plugins.vmAddons.map((addon) => ({
                ...addon,
                installed: true,
                failureAttempts: 0,
                backoffNote: null,
                outdatedBaseImage: false,
              })),
            },
            updates: {
              ...snapshot.updates,
              updateError: null,
            },
          }),
      mtproto: {
        ...snapshot.mtproto,
        authStep: 'disconnected',
        apiCredentialsConfigured: true,
        displayName: 'Alex Rivera',
        accountLabel: '@alex_dev',
        maskedPhoneHint: null,
        aiToolsEnabled: true,
      },
      telegramPolicy: {
        ...snapshot.telegramPolicy,
        blockedChatIds: snapshot.telegramPolicy.blockedChatIds.filter(
          (id) => id.trim() !== '777000',
        ),
      },
    };
  }

  if (unconfigured) {
    snapshot = {
      ...snapshot,
      models: {
        ...snapshot.models,
        activeProviderId: null,
        modelsFetchError: null,
        accounts: snapshot.models.accounts.map((acc) => ({
          ...acc,
          connected: false,
          active: false,
          maskedCredential: undefined,
        })),
      },
      activeStates: {
        ...snapshot.activeStates,
        'screen-model': 'unconfigured',
      },
    };
  }

  if (setupActive || setupPaused) {
    const steps = snapshot.provisioning.steps.map((st, idx) => ({
      ...st,
      status:
        idx < 3
          ? ('done' as const)
          : idx === 3
            ? setupPaused
              ? ('paused' as const)
              : ('active' as const)
            : ('pending' as const),
    }));
    snapshot = {
      ...snapshot,
      vm: {
        ...snapshot.vm,
        phase: 'Provisioning',
        consoleLines: [
          ...snapshot.vm.consoleLines,
          '[download] Debian 13 golden image: 312 MB / 650 MB (48%)',
          '[disk] memory-pack verified SHA-256',
          ...(setupPaused ? ['[setup] Workspace setup paused (progress saved)'] : []),
        ],
      },
      provisioning: {
        ...snapshot.provisioning,
        active: setupActive,
        paused: setupPaused,
        pausedStage: setupPaused ? 'provisioning' : null,
        progressFraction: 0.48,
        currentStep: 4,
        totalSteps: 9,
        currentLabel: setupPaused
          ? 'Workspace setup paused (progress saved)'
          : 'Downloading Linux Workspace (650 MB · 48%)',
        etaSeconds: setupPaused ? 0 : 74,
        steps,
      },
      activeStates: {
        ...snapshot.activeStates,
        'screen-home': 'step2-pairing',
      },
    };
  }

  if (downloadErrorPreset === 'network') {
    snapshot = {
      ...snapshot,
      vm: {
        ...snapshot.vm,
        desktopInstalled: false,
      },
      dictation: {
        ...snapshot.dictation,
        whisperInstalled: false,
      },
      plugins: {
        ...snapshot.plugins,
        activeInstall: null,
        vmAddons: snapshot.plugins.vmAddons.map((a) => {
          if (a.id === 'whisper') {
            return {
              ...a,
              installed: false,
              failureAttempts: 2,
              backoffNote: 'curl: (6) Could not resolve host: huggingface.co — network unreachable',
            };
          }
          if (a.id === 'desktop') {
            return {
              ...a,
              installed: false,
              failureAttempts: 1,
              backoffNote: 'curl: (28) Operation timed out after 30000 ms while downloading xfce-vnc bundle',
            };
          }
          return a;
        }),
      },
      activeStates: {
        ...snapshot.activeStates,
        'screen-computer': 'desktop-not-installed',
        'screen-plugins': 'install-progress',
      },
    };
  } else if (downloadErrorPreset === 'disk') {
    snapshot = {
      ...snapshot,
      vm: {
        ...snapshot.vm,
        phase: 'Failed',
        consoleLines: [
          ...snapshot.vm.consoleLines,
          '[download] Downloading Debian 13 (148 / 328 MB · 45%)',
          '[download] ERROR: No space left on device (ENOSPC): required 2.4 GB, available 410 MB',
        ],
      },
      provisioning: {
        ...snapshot.provisioning,
        active: false,
        paused: false,
        progressFraction: 0.45,
        currentStep: 1,
        currentLabel: 'No space left on device (ENOSPC)',
        lastError: 'No space left on device (ENOSPC): required 2.4 GB, available 410 MB',
      },
    };
  } else if (downloadErrorPreset === 'blocked') {
    snapshot = {
      ...snapshot,
      dictation: {
        ...snapshot.dictation,
        whisperInstalled: false,
      },
      plugins: {
        ...snapshot.plugins,
        activeInstall: null,
        vmAddons: snapshot.plugins.vmAddons.map((a) =>
          a.id === 'whisper'
            ? {
                ...a,
                installed: false,
                failureAttempts: 1,
                backoffNote: 'HTTP 403 Forbidden: download blocked by firewall/antivirus TLS inspection',
              }
            : a,
        ),
      },
      updates: {
        ...snapshot.updates,
        updateError: 'TLS certificate verification failed (403 blocked by proxy)',
      },
    };
  } else if (downloadErrorPreset === 'integrity') {
    snapshot = {
      ...snapshot,
      vm: {
        ...snapshot.vm,
        desktopInstalled: false,
      },
      plugins: {
        ...snapshot.plugins,
        activeInstall: null,
        vmAddons: snapshot.plugins.vmAddons.map((a) =>
          a.id === 'desktop'
            ? {
                ...a,
                installed: false,
                failureAttempts: 2,
                backoffNote: 'SHA-256 checksum mismatch for desktop-bundle.tar.zst (corrupted download)',
              }
            : a,
        ),
      },
      activeStates: {
        ...snapshot.activeStates,
        'screen-computer': 'desktop-not-installed',
      },
    };
  }

  if (
    hudMode === 'speaking' ||
    hudMode === 'listening' ||
    hudMode === 'transcribing' ||
    hudMode === 'cleanup' ||
    hudMode === 'insertion' ||
    hudMode === 'error-silence' ||
    hudMode === 'hidden-armed'
  ) {
    const resolvedPhase = hudMode === 'speaking' ? 'listening' : hudMode;
    const isRuHud = (localeOverride ?? base.locale) === 'ru';
    snapshot = {
      ...snapshot,
      dictation: {
        ...snapshot.dictation,
        hudPreviewPhase: resolvedPhase,
        hudPreviewRms:
          hudMode === 'speaking'
            ? 0.78
            : hudMode === 'listening'
              ? 0.36
              : hudMode === 'error-silence'
                ? 0.02
                : 0.14,
        hudPreviewCommitted:
          resolvedPhase === 'error-silence'
            ? ''
            : isRuHud
              ? 'Сборка зелёная — можно публиковать релиз'
              : 'Build is green — ready to ship v0.5.4',
        hudPreviewVolatile:
          resolvedPhase === 'listening'
            ? isRuHud
              ? 'и отправить заметки Алексу…'
              : 'and notify Alex on Telegram…'
            : '',
      },
      activeStates: {
        ...snapshot.activeStates,
        'screen-hud': resolvedPhase,
      },
    };
  }

  if (windowModeOverride === 'confirm_overlay' || approvalMode) {
    const isRuConfirm = (localeOverride ?? base.locale) === 'ru';
    snapshot = {
      ...snapshot,
      activeConfirmation: {
        ...snapshot.activeConfirmation,
        id: 'demo-confirm-alex',
        botTokenHex: 'demo-confirm-alex',
        title: isRuConfirm ? 'Отправить сообщение' : 'Send message',
        toolLabel: 'Telegram',
        detailBody: isRuConfirm
          ? 'Привет, Алекс! Релизная сборка готова к проверке.'
          : 'Hey Alex, the release build is green and ready for review.',
        telegramPreview: {
          chatId: 1000420001,
          recipientName: 'Alex Rivera',
          recipientUsername: '@alex_demo',
          actionLabel: isRuConfirm ? 'Отправить сообщение' : 'Send message',
          messageText: isRuConfirm
            ? 'Привет, Алекс! Релизная сборка готова к проверке.'
            : 'Hey Alex, the release build is green and ready for review.',
        },
      },
    };
  }

  return {
    screenOverride,
    localeOverride,
    themeOverride,
    windowModeOverride,
    oobeStepTarget,
    promoMode,
    approvalMode,
    bubbleMode,
    thinkingMode,
    codeMode,
    initialSnapshot: snapshot,
  };
}

const OOBE_STEP_INDEX: Record<OobeTargetStep, number> = {
  welcome: 0,
  ai: 1,
  telegram: 2,
  computer: 3,
  finish: 4,
};

const rootElement = document.getElementById('root');
if (!rootElement) {
  throw new Error('Root mount element #root not found');
}

function sanitizePromoMtproto(mtproto: MtprotoAccountStatus): MtprotoAccountStatus {
  return {
    ...mtproto,
    displayName: 'Alex Rivera',
    accountLabel: '@alex_dev',
    maskedPhoneHint: null,
  };
}

function sanitizePromoSnapshot(snap: AppSnapshot): AppSnapshot {
  const preserveDownloadErrors =
    typeof window !== 'undefined' &&
    Boolean(new URLSearchParams(window.location.search).get('downloadError'));

  return {
    ...snap,
    ...(preserveDownloadErrors
      ? {}
      : {
          vm: {
            ...snap.vm,
            desktopInstalled: true,
          },
          provisioning: {
            ...snap.provisioning,
            lastError: null,
          },
          plugins: {
            ...snap.plugins,
            activeInstall: null,
            vmAddons: snap.plugins.vmAddons.map((addon) => ({
              ...addon,
              installed: true,
              failureAttempts: 0,
              backoffNote: null,
              outdatedBaseImage: false,
            })),
          },
          updates: {
            ...snap.updates,
            updateError: null,
          },
        }),
    mtproto: sanitizePromoMtproto(snap.mtproto),
    telegramPolicy: {
      ...snap.telegramPolicy,
      blockedChatIds: snap.telegramPolicy.blockedChatIds.filter(
        (id) => id.trim() !== '777000',
      ),
    },
  };
}

function isAppSnapshot(value: unknown): value is AppSnapshot {
  return (
    typeof value === 'object' &&
    value !== null &&
    'mtproto' in value &&
    'telegramPolicy' in value &&
    'activeScreen' in value
  );
}

interface PromoMicEmitInput {
  readonly rms?: number;
  readonly level?: number;
  readonly peak?: number;
  readonly dbfs?: number;
  readonly speaking?: boolean;
  readonly device?: string;
}

type PromoBridge = DictatorLiberatedBridge & {
  triggerSecretRequest?: (name?: string, reason?: string) => void;
};

function createPromoSanitizedBridge(
  rawBridge: DictatorLiberatedBridge,
  initialSnapshot: AppSnapshot,
): {
  readonly bridge: PromoBridge;
  readonly emitMicLevel: (input: PromoMicEmitInput) => void;
} {
  const micListeners = new Set<(sample: MicLevelSample) => void>();
  const snapshotListeners = new Set<(snap: AppSnapshot) => void>();
  let latestSnapshot: AppSnapshot = sanitizePromoSnapshot(initialSnapshot);
  let promoPendingSecrets: readonly PendingSecretRequest[] = [];

  const withPromoSecrets = (snap: AppSnapshot): AppSnapshot => {
    const sanitized = sanitizePromoSnapshot(snap);
    if (promoPendingSecrets.length === 0) {
      latestSnapshot = sanitized;
      return sanitized;
    }
    const existingIds = new Set(sanitized.secrets.pendingRequests.map((r) => r.id));
    const injected = promoPendingSecrets.filter((r) => !existingIds.has(r.id));
    const merged: AppSnapshot = {
      ...sanitized,
      secrets: {
        ...sanitized.secrets,
        pendingRequests: [...injected, ...sanitized.secrets.pendingRequests],
      },
    };
    latestSnapshot = merged;
    return merged;
  };

  const emitSnapshot = (snap: AppSnapshot) => {
    const next = withPromoSecrets(snap);
    for (const listener of snapshotListeners) {
      listener(next);
    }
  };

  const triggerSecretRequest = (name?: string, reason?: string) => {
    const secretName = name?.trim() || 'api.normahub.token';
    const secretReason =
      reason?.trim() ||
      (latestSnapshot.locale === 'ru'
        ? 'Токен для доступа к Norma API'
        : 'Token for accessing Norma API');
    const nextReq: PendingSecretRequest = {
      id: `promo-secret-${Date.now()}`,
      secretName,
      reason: secretReason,
      requestedSecondsAgo: 0,
      timeoutSeconds: 180,
    };
    promoPendingSecrets = [nextReq, ...promoPendingSecrets];
    emitSnapshot(latestSnapshot);
  };

  const emitMicLevel = (input: PromoMicEmitInput) => {
    const rawLevel =
      typeof input.level === 'number'
        ? input.level
        : typeof input.rms === 'number'
          ? input.rms
          : 0;
    const level = Math.max(0, Math.min(1, rawLevel));
    const peak = Math.max(
      level,
      Math.min(1, typeof input.peak === 'number' ? input.peak : Math.min(1, level + 0.14)),
    );
    const speaking = typeof input.speaking === 'boolean' ? input.speaking : level > 0.12;
    const dbfs =
      typeof input.dbfs === 'number'
        ? input.dbfs
        : speaking
          ? Math.round(-40 + level * 32)
          : -68;
    const sample: MicLevelSample = {
      level,
      peak,
      dbfs,
      speaking,
      device: input.device ?? 'auto-builtin',
    };
    for (const listener of micListeners) {
      listener(sample);
    }
  };

  const bridge = new Proxy(rawBridge, {
    get(target, prop, receiver) {
      if (prop === 'triggerSecretRequest') {
        return triggerSecretRequest;
      }

      if (prop === 'subscribe') {
        return <K extends BridgeEventName>(
          event: K,
          handler: (payload: BridgeEventMap[K]) => void,
        ): (() => void) => {
          if (event === 'dictator-liberated://mic-level') {
            const micHandler = handler as unknown as (sample: MicLevelSample) => void;
            micListeners.add(micHandler);
            const rawUnsub = target.subscribe(event, handler);
            return () => {
              micListeners.delete(micHandler);
              rawUnsub();
            };
          }
          if (event === 'app://snapshot-updated') {
            const snapHandler = handler as unknown as (p: AppSnapshot) => void;
            snapshotListeners.add(snapHandler);
            const rawUnsub = target.subscribe(event, ((payload: AppSnapshot) => {
              snapHandler(withPromoSecrets(payload));
            }) as (payload: BridgeEventMap[K]) => void);
            return () => {
              snapshotListeners.delete(snapHandler);
              rawUnsub();
            };
          }
          if (event === 'telegram://mtproto-auth-state') {
            return target.subscribe(event, ((payload: MtprotoAccountStatus) => {
              (handler as (p: MtprotoAccountStatus) => void)(sanitizePromoMtproto(payload));
            }) as (payload: BridgeEventMap[K]) => void);
          }
          return target.subscribe(event, handler);
        };
      }

      if (prop === 'onMicLevel') {
        const rawOnMicLevel = Reflect.get(target, prop, target) as
          | ((handler: (sample: MicLevelSample) => void) => () => void)
          | undefined;
        return (handler: (sample: MicLevelSample) => void): (() => void) => {
          micListeners.add(handler);
          const rawUnsub = rawOnMicLevel ? rawOnMicLevel.call(target, handler) : () => undefined;
          return () => {
            micListeners.delete(handler);
            rawUnsub();
          };
        };
      }

      if (
        prop === 'respondSecretRequest' ||
        prop === 'approvePendingSecret' ||
        prop === 'declinePendingSecret'
      ) {
        const value = Reflect.get(target, prop, receiver);
        if (typeof value === 'function') {
          return (...args: unknown[]) => {
            const reqId = typeof args[0] === 'string' ? args[0] : null;
            if (reqId && promoPendingSecrets.some((r) => r.id === reqId)) {
              const matched = promoPendingSecrets.find((r) => r.id === reqId);
              promoPendingSecrets = promoPendingSecrets.filter((r) => r.id !== reqId);
              if (prop !== 'declinePendingSecret' && typeof args[1] === 'string' && args[1].trim() && matched) {
                const opts = (args[2] as { name?: string; exportToVm?: boolean } | undefined) ?? undefined;
                return target
                  .saveSecret(opts?.name?.trim() || matched.secretName, args[1], opts?.exportToVm ?? true)
                  .then((resolved) => {
                    const merged = withPromoSecrets(resolved);
                    emitSnapshot(merged);
                    return merged;
                  });
              }
              const next = withPromoSecrets({
                ...latestSnapshot,
                secrets: {
                  ...latestSnapshot.secrets,
                  pendingRequests: latestSnapshot.secrets.pendingRequests.filter((r) => r.id !== reqId),
                },
              });
              emitSnapshot(next);
              return Promise.resolve(next);
            }
            const result = (value as (...a: unknown[]) => unknown).apply(target, args);
            if (result && typeof (result as PromiseLike<unknown>).then === 'function') {
              return (result as Promise<unknown>).then((resolved) =>
                isAppSnapshot(resolved) ? withPromoSecrets(resolved) : resolved,
              );
            }
            return isAppSnapshot(result) ? withPromoSecrets(result) : result;
          };
        }
      }

      const value = Reflect.get(target, prop, receiver);
      if (typeof value !== 'function') {
        return value;
      }

      return (...args: unknown[]) => {
        const result = (value as (...a: unknown[]) => unknown).apply(target, args);
        if (result && typeof (result as PromiseLike<unknown>).then === 'function') {
          return (result as Promise<unknown>).then((resolved) =>
            isAppSnapshot(resolved) ? withPromoSecrets(resolved) : resolved,
          );
        }
        return isAppSnapshot(result) ? withPromoSecrets(result) : result;
      };
    },
  }) as PromoBridge;

  return { bridge, emitMicLevel };
}

const previewConfig = buildPreviewOverrides();
const rawPreviewBridge = createMockBridge(previewConfig.initialSnapshot);
let previewBridge: DictatorLiberatedBridge = rawPreviewBridge;

if (previewConfig.windowModeOverride === 'reply_toast') {
  const isRuToast = previewConfig.initialSnapshot.locale === 'ru';
  const toastPayload = {
    conversationId: 'conv-demo-alex',
    title: isRuToast ? 'Сообщение Алексу' : 'Message to Alex',
    preview: isRuToast
      ? 'Написал Алексу (@alex_demo): «Релизная сборка готова к проверке» — доставлено.'
      : 'Sent Telegram message to Alex Rivera (@alex_demo) — delivered.',
    timestampMs: Date.now(),
  };
  (previewBridge as unknown as { getActiveReplyToast?: () => Promise<typeof toastPayload> }).getActiveReplyToast =
    async () => toastPayload;
}

if (previewConfig.windowModeOverride === 'confirm_overlay' || previewConfig.approvalMode) {
  const demoConfirm = previewConfig.initialSnapshot.activeConfirmation;
  (
    previewBridge as unknown as {
      getActiveConfirmationPrompt?: () => Promise<typeof demoConfirm>;
    }
  ).getActiveConfirmationPrompt = async () => demoConfirm;
}

if (previewConfig.promoMode) {
  const promoWrapped = createPromoSanitizedBridge(rawPreviewBridge, previewConfig.initialSnapshot);
  previewBridge = promoWrapped.bridge;
  if (typeof window !== 'undefined') {
    const promoWindow = window as Window & {
      __dictatorPromoBridge?: PromoBridge;
      __dictatorPromoEmitMicLevel?: (input: PromoMicEmitInput) => void;
    };
    promoWindow.__dictatorPromoBridge = promoWrapped.bridge;
    promoWindow.__dictatorPromoEmitMicLevel = promoWrapped.emitMicLevel;
  }
}

if (typeof window !== 'undefined') {
  if (previewConfig.approvalMode) {
    window.setTimeout(() => {
      const b = rawPreviewBridge as unknown as {
        emit?: (event: string, payload: unknown) => void;
      };
      b.emit?.('confirm://prompt-opened', previewConfig.initialSnapshot.activeConfirmation);
    }, 180);
  }
  if (previewConfig.bubbleMode) {
    const isRuBubble = previewConfig.initialSnapshot.locale === 'ru';
    const baseOnChatStream = previewBridge.onChatStream?.bind(previewBridge);
    (
      previewBridge as unknown as {
        onChatStream?: (listener: (event: unknown) => void) => () => void;
      }
    ).onChatStream = (listener: (event: unknown) => void) => {
      const unsub = baseOnChatStream ? baseOnChatStream(listener as never) : () => undefined;
      const timer = window.setTimeout(() => {
        listener({
          conversationId: 'conv-demo-alex',
          title: isRuBubble ? 'Сообщение Алексу' : 'Message to Alex',
          done: true,
          fullText: isRuBubble
            ? 'Написал Алексу (@alex_demo): «Релизная сборка готова к проверке» — сообщение доставлено.'
            : 'Sent Telegram message to Alex Rivera (@alex_demo) — delivered.',
        });
      }, 120);
      return () => {
        window.clearTimeout(timer);
        unsub();
      };
    };
  }
  if (previewConfig.thinkingMode && previewBridge.hermesGetConversation) {
    const baseGetConv = previewBridge.hermesGetConversation.bind(previewBridge);
    const isRuThinking = previewConfig.initialSnapshot.locale === 'ru';
    previewBridge.hermesGetConversation = async (conversationId: string) => {
      const detail = await baseGetConv(conversationId);
      const now = Date.now();
      return {
        ...detail,
        messages: [
          {
            id: 'demo-think-u1',
            role: 'user' as const,
            content: isRuThinking
              ? 'Проверь, почему контекст показывал 269 токенов'
              : 'Check why context usage showed 269 tokens',
            createdAtMs: now - 45_000,
            status: 'complete' as const,
          },
          {
            id: 'demo-think-a1',
            role: 'assistant' as const,
            content: isRuThinking
              ? 'Найдено: вспомогательный вызов авто-генерации заголовка (269 токенов) перезаписывал последний usage. Переключил на пиковое значение за ход.'
              : 'Found it: the trailing 269-token auto-title call was overwriting last_llm_usage. Switched to peak single-call usage per turn.',
            reasoning: isRuThinking
              ? '1. Проверяю crates/core/src/proxy.rs (last_llm_usage).\n2. Вижу, что авто-генерация названия чата перезаписывает основной счётчик.\n3. Заменяю на VecDeque recent_llm_usages с выбором максимума за ход.'
              : '1. Inspecting crates/core/src/proxy.rs (last_llm_usage).\n2. Trailing auto-title call overwrote the main prompt token count.\n3. Replacing with bounded VecDeque picking peak call per turn.',
            thinkingDurationMs: 14_000,
            model: 'deepseek-v3.1-flash-1017',
            createdAtMs: now - 30_000,
            status: 'complete' as const,
          },
          {
            id: 'demo-think-u2',
            role: 'user' as const,
            content: isRuThinking
              ? 'Покажи живой спиннер раздумий модели'
              : 'Show the live model thinking spinner',
            createdAtMs: now - 4_000,
            status: 'complete' as const,
          },
          {
            id: 'demo-think-a2',
            role: 'assistant' as const,
            content: '',
            reasoning: isRuThinking
              ? 'Анализирую контекст рабочего пространства и проверяю доступные инструменты…'
              : 'Analyzing workspace context and inspecting active tools…',
            model: 'deepseek-v3.1-flash-1017',
            createdAtMs: now - 2_000,
            status: 'streaming' as const,
          },
        ],
      };
    };
  }
  if (previewConfig.codeMode && previewBridge.hermesGetConversation) {
    const baseGetConv = previewBridge.hermesGetConversation.bind(previewBridge);
    const isRuCode = previewConfig.initialSnapshot.locale === 'ru';
    const ticTacToeDiff = [
      '--- /dev/null',
      '+++ b/tic-tac-toe.html',
      '@@ -0,0 +1,24 @@',
      '+<!DOCTYPE html>',
      '+<html lang="ru">',
      '+<head>',
      '+  <meta charset="UTF-8" />',
      '+  <title>Крестики-нолики</title>',
      '+  <style>',
      '+    body { display: grid; place-items: center; min-height: 100vh; background: #111; color: #f5f5f5; font-family: system-ui; }',
      '+    .board { display: grid; grid-template-columns: repeat(3, 96px); gap: 8px; }',
      '+    .cell { width: 96px; height: 96px; font-size: 40px; border-radius: 12px; border: 1px solid #333; background: #1d1d1f; color: #fff; cursor: pointer; }',
      '+  </style>',
      '+</head>',
      '+<body>',
      '+  <div class="board" id="board"></div>',
      '+  <script>',
      '+    const board = document.getElementById("board");',
      '+    let turn = "X";',
      '+    const cells = Array.from({ length: 9 }, () => "");',
      '+    cells.forEach((_, idx) => {',
      '+      const btn = document.createElement("button");',
      '+      btn.className = "cell";',
      '+      btn.onclick = () => { if (!cells[idx]) { cells[idx] = turn; btn.textContent = turn; turn = turn === "X" ? "O" : "X"; } };',
      '+      board.appendChild(btn);',
      '+    });',
      '+  </script>',
      '+</body>',
      '+</html>',
    ].join('\n');
    previewBridge.hermesGetConversation = async (conversationId: string) => {
      const detail = await baseGetConv(conversationId);
      const now = Date.now();
      return {
        ...detail,
        messages: [
          {
            id: 'demo-code-u1',
            role: 'user' as const,
            content: isRuCode
              ? 'Напиши крестики-нолики на HTML/CSS/JS и отправь Алексу'
              : 'Write a Tic-Tac-Toe game in HTML/CSS/JS and send it to Alex',
            createdAtMs: now - 32_000,
            status: 'complete' as const,
          },
          {
            id: 'demo-code-a1',
            role: 'assistant' as const,
            content: isRuCode
              ? 'Готово! Написал игру `tic-tac-toe.html`, проверил рендер в headless Chromium и отправил файл Алексу в Telegram.'
              : 'Done! Created `tic-tac-toe.html`, verified the render in headless Chromium, and sent the file to Alex on Telegram.',
            model: 'deepseek-v3.1-flash-1017',
            createdAtMs: now - 12_000,
            status: 'complete' as const,
            toolInvocations: [
              {
                id: 'proxy-tc-write-1',
                toolName: 'write_file',
                displayName: 'Write File',
                source: 'standard' as const,
                mcpServer: null,
                status: 'completed' as const,
                startedAtMs: now - 28_000,
                finishedAtMs: now - 25_000,
                summary: ticTacToeDiff,
                isError: false,
              },
              {
                id: 'proxy-tc-term-2',
                toolName: 'terminal',
                displayName: 'Terminal',
                source: 'standard' as const,
                mcpServer: null,
                status: 'completed' as const,
                startedAtMs: now - 24_000,
                finishedAtMs: now - 19_000,
                summary: '$ chromium --headless --screenshot=tictactoe.png tic-tac-toe.html',
                isError: false,
              },
              {
                id: 'mcp-tg-send-file-3',
                toolName: 'telegram_send_file',
                displayName: 'Send Telegram File',
                source: 'dictator_liberated_mcp' as const,
                mcpServer: 'dictator_liberated_host_bridge',
                status: 'completed' as const,
                startedAtMs: now - 18_000,
                finishedAtMs: now - 13_000,
                summary: 'File sent',
                isError: false,
              },
            ],
          },
        ],
      };
    };
  }

  if (
    !previewConfig.thinkingMode &&
    !previewConfig.codeMode &&
    previewBridge.hermesListConversations &&
    previewBridge.hermesGetConversation
  ) {
    const baseListConvs = previewBridge.hermesListConversations.bind(previewBridge);
    const baseGetConv = previewBridge.hermesGetConversation.bind(previewBridge);
    const isRuTg = previewConfig.initialSnapshot.locale === 'ru';
    const recentBaseMs = Date.now() - 2 * 60_000;

    previewBridge.hermesListConversations = async () => {
      const list = await baseListConvs();
      return list.map((item) =>
        item.id === 'conv-tg-1'
          ? {
              ...item,
              title: isRuTg ? 'Ночное сообщение' : item.title,
              updatedAtMs: recentBaseMs,
              createdAtMs: recentBaseMs - 120_000,
            }
          : item,
      );
    };

    previewBridge.hermesGetConversation = async (conversationId: string) => {
      const detail = await baseGetConv(conversationId);
      if (detail.summary.id !== 'conv-tg-1') {
        return detail;
      }
      const patchedSummary = {
        ...detail.summary,
        title: isRuTg ? 'Ночное сообщение' : detail.summary.title,
        updatedAtMs: recentBaseMs,
        createdAtMs: recentBaseMs - 120_000,
      };
      if (!isRuTg) {
        return {
          summary: patchedSummary,
          messages: detail.messages.map((m, idx) => ({
            ...m,
            createdAtMs: recentBaseMs - (detail.messages.length - 1 - idx) * 20_000,
          })),
        };
      }
      const ruTexts: Record<string, string> = {
        'msg-t-1': 'Привет, это ты отвечаешь за владельца? Передай ему, что я ещё не сплю.',
        'msg-t-2':
          'Привет, Alex! Да, я AI-ассистент владельца — сейчас его нет у компьютера. Личные файлы и действия от его имени я не выполняю, но уже сохранил заметку на его компьютере, чтобы он увидел сообщение.',
        'msg-t-3': 'Супер, спасибо! И передай ещё, что сборка на стейджинге прошла чисто.',
        'msg-t-4': 'Принял — добавил это в заметку для владельца.',
        'msg-t-5': 'Подведи итог, что Alex писал, пока меня не было.',
        'msg-t-6':
          'Alex Rivera (@alex_demo) написал, что ещё не спит и сборка на стейджинге прошла чисто. Заметка сохранена в `~/.local/share/dictator-liberated/notes/note-demo.md`.',
      };
      return {
        summary: patchedSummary,
        messages: detail.messages.map((m, idx) => ({
          ...m,
          content: ruTexts[m.id] ?? m.content,
          createdAtMs: recentBaseMs - (detail.messages.length - 1 - idx) * 20_000,
        })),
      };
    };
  }
}

if (previewConfig.oobeStepTarget && typeof window !== 'undefined') {
  const targetIdx = OOBE_STEP_INDEX[previewConfig.oobeStepTarget];
  window.setTimeout(() => {
    const pills = document.querySelectorAll<HTMLButtonElement>('.sen-oobe-step-pill');
    const targetBtn = pills[targetIdx];
    if (targetBtn) {
      targetBtn.click();
    }
  }, 60);
}

if (typeof window !== 'undefined') {
  let mockOauthTimer: number | null = null;
  const origStartOAuth = previewBridge.startNormahubOAuth.bind(previewBridge);
  const origCancelOAuth = previewBridge.cancelOAuth.bind(previewBridge);
  const origConnectKey = previewBridge.connectApiKeyProvider.bind(previewBridge);
  const origSetModelConfig = previewBridge.setModelConfig.bind(previewBridge);

  previewBridge.startNormahubOAuth = async () => {
    if (mockOauthTimer !== null) {
      window.clearTimeout(mockOauthTimer);
      mockOauthTimer = null;
    }
    const pendingSnap = await origStartOAuth();
    mockOauthTimer = window.setTimeout(() => {
      mockOauthTimer = null;
      void (async () => {
        await origCancelOAuth();
        const connectedSnap = await origConnectKey('normahub', 'nh_oauth_demo_token_9f2a');
        await origSetModelConfig({
          accounts: connectedSnap.models.accounts.map((acc) =>
            acc.id === 'normahub' || acc.kind === 'normahub'
              ? { ...acc, authMethod: 'oauth-pkce' as const }
              : acc,
          ),
        });
      })();
    }, 950);
    return pendingSnap;
  };

  previewBridge.cancelOAuth = async () => {
    if (mockOauthTimer !== null) {
      window.clearTimeout(mockOauthTimer);
      mockOauthTimer = null;
    }
    return origCancelOAuth();
  };

  const dlPreset = new URLSearchParams(window.location.search).get('downloadError');
  if (dlPreset) {
    const origSubscribe = previewBridge.subscribe.bind(previewBridge);
    const origGetSnapshot = previewBridge.getSnapshot.bind(previewBridge);
    const origRetryPlugin = previewBridge.retryFailedPlugin.bind(previewBridge);
    const origInstallPlugin = previewBridge.installPlugin.bind(previewBridge);
    const origStartProv = previewBridge.startProvisioning.bind(previewBridge);
    const origCheckUpdates = previewBridge.checkUpdates.bind(previewBridge);
    const origInstallAppUpdate = previewBridge.installAppUpdate.bind(previewBridge);

    let dlOverridePatch: Partial<AppSnapshot> = {};
    const snapListeners = new Set<(snap: AppSnapshot) => void>();

    const mergeDlSnapshot = (baseSnap: AppSnapshot): AppSnapshot => ({
      ...baseSnap,
      ...dlOverridePatch,
      vm: dlOverridePatch.vm ? { ...baseSnap.vm, ...dlOverridePatch.vm } : baseSnap.vm,
      dictation: dlOverridePatch.dictation
        ? { ...baseSnap.dictation, ...dlOverridePatch.dictation }
        : baseSnap.dictation,
      plugins: dlOverridePatch.plugins
        ? { ...baseSnap.plugins, ...dlOverridePatch.plugins }
        : baseSnap.plugins,
      provisioning: dlOverridePatch.provisioning
        ? { ...baseSnap.provisioning, ...dlOverridePatch.provisioning }
        : baseSnap.provisioning,
      updates: dlOverridePatch.updates
        ? { ...baseSnap.updates, ...dlOverridePatch.updates }
        : baseSnap.updates,
    });

    const broadcastDlPatch = async (patch: Partial<AppSnapshot>): Promise<AppSnapshot> => {
      dlOverridePatch = { ...dlOverridePatch, ...patch };
      const merged = mergeDlSnapshot(await origGetSnapshot());
      for (const fn of snapListeners) {
        fn(merged);
      }
      return merged;
    };

    previewBridge.getSnapshot = async () => mergeDlSnapshot(await origGetSnapshot());
    previewBridge.subscribe = (<K extends BridgeEventName>(
      event: K,
      handler: (payload: BridgeEventMap[K]) => void,
    ) => {
      if (event === 'app://snapshot-updated') {
        const wrapped = (snap: BridgeEventMap['app://snapshot-updated']) => {
          (handler as (p: AppSnapshot) => void)(mergeDlSnapshot(snap));
        };
        snapListeners.add(handler as (p: AppSnapshot) => void);
        const unsub = origSubscribe(event, wrapped as (payload: BridgeEventMap[K]) => void);
        return () => {
          snapListeners.delete(handler as (p: AppSnapshot) => void);
          unsub();
        };
      }
      return origSubscribe(event, handler);
    }) as DictatorLiberatedBridge['subscribe'];

    const simulatePluginRecovery = async (addonId: string): Promise<AppSnapshot> => {
      const current = await previewBridge.getSnapshot();
      const target = current.plugins.vmAddons.find((a) => a.id === addonId);
      const addonName = target?.name ?? addonId;
      const startSnap = await broadcastDlPatch({
        plugins: {
          ...current.plugins,
          vmAddons: current.plugins.vmAddons.map((a) =>
            a.id === addonId ? { ...a, backoffNote: null } : a,
          ),
          activeInstall: {
            addonId,
            addonName,
            sizeLabel: target?.sizeLabel ?? '240 MB',
            stageIndex: 5,
            stageTotal: 14,
            stageName: 'Downloading',
            progressPercent: 28,
            elapsedSeconds: 2,
            logLines: [`[${addonId}] Retrying download…`],
          },
        },
      });
      window.setTimeout(() => {
        void previewBridge.getSnapshot().then((mid) =>
          broadcastDlPatch({
            plugins: {
              ...mid.plugins,
              activeInstall: {
                addonId,
                addonName,
                sizeLabel: target?.sizeLabel ?? '240 MB',
                stageIndex: 9,
                stageTotal: 14,
                stageName: 'Verifying',
                progressPercent: 72,
                elapsedSeconds: 5,
                logLines: [`[${addonId}] Downloading 72%…`, `[${addonId}] Verifying SHA-256…`],
              },
            },
          }),
        );
      }, 350);
      window.setTimeout(() => {
        void previewBridge.getSnapshot().then((doneSnap) =>
          broadcastDlPatch({
            vm:
              addonId === 'desktop'
                ? { ...doneSnap.vm, desktopInstalled: true }
                : doneSnap.vm,
            dictation:
              addonId === 'whisper'
                ? { ...doneSnap.dictation, whisperInstalled: true }
                : doneSnap.dictation,
            plugins: {
              ...doneSnap.plugins,
              activeInstall: null,
              vmAddons: doneSnap.plugins.vmAddons.map((a) =>
                a.id === addonId
                  ? { ...a, installed: true, failureAttempts: 0, backoffNote: null }
                  : a,
              ),
            },
          }),
        );
      }, 850);
      return startSnap;
    };

    previewBridge.retryFailedPlugin = async (addonId: string) => {
      if (addonId) return simulatePluginRecovery(addonId);
      return origRetryPlugin(addonId);
    };
    previewBridge.installPlugin = async (addonId: string) => {
      if (addonId) return simulatePluginRecovery(addonId);
      return origInstallPlugin(addonId);
    };
    previewBridge.startProvisioning = async () => {
      const cur = await previewBridge.getSnapshot();
      const startSnap = await broadcastDlPatch({
        vm: { ...cur.vm, phase: 'Provisioning' },
        provisioning: {
          ...cur.provisioning,
          active: true,
          lastError: null,
          progressFraction: 0.42,
          currentStep: 2,
          currentLabel: 'Downloading Debian 13 (140 / 328 MB · 42%)',
        },
      });
      window.setTimeout(() => {
        void previewBridge.getSnapshot().then((doneSnap) =>
          broadcastDlPatch({
            vm: { ...doneSnap.vm, phase: 'Ready' },
            provisioning: {
              ...doneSnap.provisioning,
              active: false,
              lastError: null,
              progressFraction: 1,
              currentStep: 9,
              currentLabel: 'Workspace Ready',
            },
          }),
        );
      }, 850);
      return startSnap;
    };
    previewBridge.checkUpdates = async () => {
      const cur = await previewBridge.getSnapshot();
      await broadcastDlPatch({
        updates: { ...cur.updates, updateError: null },
      });
      return origCheckUpdates();
    };
    previewBridge.installAppUpdate = async () => {
      const cur = await previewBridge.getSnapshot();
      await broadcastDlPatch({
        updates: { ...cur.updates, updateError: null },
      });
      return origInstallAppUpdate();
    };
    void origStartProv;
  }
}

createRoot(rootElement).render(
  <StrictMode>
    <App
      bridge={previewBridge}
      initialSnapshot={previewConfig.initialSnapshot}
      defaultTheme={previewConfig.themeOverride}
      initialLocale={previewConfig.localeOverride}
      initialScreen={previewConfig.screenOverride}
      windowMode={previewConfig.windowModeOverride}
    />
  </StrictMode>,
);
