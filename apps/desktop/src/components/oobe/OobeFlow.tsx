import {
  createTranslator,
  getDirection,
  SUPPORTED_LOCALES,
  type SupportedLocale,
} from '@dictator-liberated/i18n';
import type { ThemeMode } from '@dictator-liberated/design-tokens';
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
} from 'react';
import {
  useBridge,
  type BotFatherStatus,
  type MtprotoAccountStatus,
  type VmPhase,
} from '../../bridge';
import { useMotion, useTheme } from '../../theme';
import { AiParticleOrb } from '../../screens/s02_home/AiParticleOrb';
import { MtprotoAuthFlow } from '../mtproto/MtprotoAuthFlow';
import {
  extractWorkspaceErrorFromSnapshot,
  isComponentStrictlyInstalled,
} from '../../utils/downloadErrors';
import {
  AUTH_CONFIRMED_EVENT,
  Badge,
  Button,
  CheckCircleIcon,
  ChevronLeftIcon,
  ChevronRightIcon,
  ComputerVmIcon,
  CopyIcon,
  DownloadErrorBanner,
  ExternalLinkIcon,
  GlobeIcon,
  HardDriveIcon,
  LinkIcon,
  MicIcon,
  PlayIcon,
  ProviderIcon,
  RefreshIcon,
  SecretInput,
  SegmentedControl,
  SelectMenu,
  ShieldCheckIcon,
  getAuthStatusCopy,
  resolveAuthProviderIcon,
  SparkleCpuIcon,
  StopSquareIcon,
  TextInput,
  UpdatesDownloadIcon,
  WarningTriangleIcon,
  type ProviderIconId,
} from '../ui';
import './oobe.css';
import '../../screens/s09_s15_styles.css';

type OobeStep = 'welcome' | 'ai' | 'telegram' | 'computer' | 'finish';
type OobeProviderChoice = 'normahub' | 'openai' | 'anthropic' | 'openrouter' | 'local' | 'custom';
type OobeLocalKind = 'local-ollama' | 'local-lmstudio';
type OobeCustomProtocol = 'chat-completions' | 'responses';
type TransitionDirection = 'forward' | 'backward';

const OOBE_STEP_ORDER: readonly OobeStep[] = [
  'welcome',
  'ai',
  'telegram',
  'computer',
  'finish',
];
const LOCAL_OLLAMA_DEFAULT_URL = 'http://127.0.0.1:11434/v1';
const LOCAL_LMSTUDIO_DEFAULT_URL = 'http://127.0.0.1:1234/v1';
const CUSTOM_URL_PLACEHOLDER = 'https://api.example.com/v1';
const STAGE_TRANSITION_MS = 320;

const LOCALE_LABELS: Record<SupportedLocale, string> = {
  en: 'English',
  ru: 'Русский',
  uk: 'Українська',
  es: 'Español',
  it: 'Italiano',
  fa: 'فارسی',
};

type ExtendedMtprotoStatus = MtprotoAccountStatus & {
  readonly displayName?: string | null;
  readonly avatarDataUrl?: string | null;
};

type ExtendedBotFatherStatus = BotFatherStatus & {
  readonly botAvatarDataUrl?: string | null;
};

export interface ThemeChangeOrigin {
  readonly x: number;
  readonly y: number;
}

export interface OobeFlowProps {
  readonly onThemeChange: (nextTheme: ThemeMode, origin?: ThemeChangeOrigin) => void;
  readonly workspaceSetupActive?: boolean;
  readonly workspaceSetupPaused?: boolean;
  readonly workspaceSetupWhisper?: boolean;
  readonly workspaceSetupError?: string | null;
  readonly onStartWorkspaceSetup?: (installWhisper: boolean) => Promise<void> | void;
  readonly onPauseWorkspaceSetup?: () => Promise<void> | void;
  readonly onResumeWorkspaceSetup?: () => Promise<void> | void;
  readonly onDismissOobe?: () => void;
}

function isDefaultLocalServerUrl(raw: string): boolean {
  const normalized = raw.trim().toLowerCase().replace(/\/+$/, '');
  return (
    normalized === LOCAL_OLLAMA_DEFAULT_URL ||
    normalized === LOCAL_LMSTUDIO_DEFAULT_URL ||
    normalized === 'http://localhost:11434/v1' ||
    normalized === 'http://localhost:1234/v1'
  );
}

function resolveActiveProviderIcon(providerId: string | null): ProviderIconId | null {
  switch (providerId) {
    case 'normahub':
    case 'normahub.cc':
      return 'normahub';
    case 'openai':
      return 'openai';
    case 'anthropic':
      return 'anthropic';
    case 'openrouter':
      return 'openrouter';
    case 'xai':
      return 'xai';
    case 'local-ollama':
    case 'ollama-cloud':
      return 'ollama';
    case 'local-lmstudio':
      return 'lmstudio';
    case 'custom-endpoint':
      return 'custom';
    default:
      return null;
  }
}

function extractInitials(rawLabel: string | null | undefined): string {
  const cleaned = (rawLabel ?? '').replace(/^@/, '').trim();
  if (!cleaned) return 'TG';
  const parts = cleaned.split(/\s+/).filter(Boolean);
  if (parts.length >= 2) {
    return `${parts[0]?.[0] ?? ''}${parts[1]?.[0] ?? ''}`.toUpperCase();
  }
  return cleaned.slice(0, 2).toUpperCase();
}

export function OobeFlow({
  onThemeChange,
  workspaceSetupActive = false,
  workspaceSetupPaused = false,
  workspaceSetupError = null,
  onStartWorkspaceSetup,
  onPauseWorkspaceSetup,
  onResumeWorkspaceSetup,
  onDismissOobe,
}: OobeFlowProps) {
  const { bridge, snapshot, runAction, pushToast } = useBridge();
  const { reducedMotion } = useMotion();
  const { mode: activeThemeMode, resolvedTheme } = useTheme();
  const tr = useMemo(() => createTranslator(snapshot.locale), [snapshot.locale]);
  const dir = getDirection(snapshot.locale);

  const tOpt = useCallback(
    (key: string, fallback: string): string => {
      const translated = (tr.t as (k: string) => string)(key);
      return translated === key ? fallback : translated;
    },
    [tr],
  );

  const formatVmPhase = useCallback(
    (phase: VmPhase): string => {
      switch (phase) {
        case 'NotProvisioned':
          return tOpt('vm.phase.notProvisioned', 'Not set up yet');
        case 'Stopped':
          return tOpt('vm.phase.stopped', 'Stopped');
        case 'Provisioning': {
          const pct = Math.round(snapshot.provisioning.progressFraction * 100);
          const base = tOpt('vm.phase.provisioning', 'Setting up').replace(/…$/, '');
          return pct > 0 ? `${base} (${pct}%)` : `${base}…`;
        }
        case 'InstallingPlugin': {
          const pct = Math.round(snapshot.plugins.activeInstall?.progressPercent ?? 0);
          const base = tOpt('vm.phase.installingPlugin', 'Installing add-on').replace(/…$/, '');
          return pct > 0 ? `${base} (${pct}%)` : `${base}…`;
        }
        case 'Starting':
          return tOpt('vm.phase.starting', 'Starting…');
        case 'Ready':
          return tOpt('vm.phase.ready', 'Running');
        case 'Failed':
          return tOpt('vm.phase.failed', 'Needs attention');
      }
    },
    [tOpt, snapshot.provisioning.progressFraction, snapshot.plugins.activeInstall?.progressPercent],
  );

  const [step, setStep] = useState<OobeStep>('welcome');
  const [exitingStep, setExitingStep] = useState<OobeStep | null>(null);
  const [direction, setDirection] = useState<TransitionDirection>('forward');
  const [transitionSeq, setTransitionSeq] = useState(0);
  const exitTimerRef = useRef<number | null>(null);

  const [selectedProvider, setSelectedProvider] = useState<OobeProviderChoice>(() => {
    const activeId = snapshot.models.activeProviderId;
    const isActiveConnected = activeId
      ? snapshot.models.accounts.some((a) => a.id === activeId && (a.connected || a.active))
      : false;
    if (isActiveConnected && activeId) {
      if (
        activeId === 'normahub' ||
        activeId === 'openai' ||
        activeId === 'anthropic' ||
        activeId === 'openrouter'
      ) {
        return activeId;
      }
      if (activeId === 'ollama' || activeId === 'lm-studio' || activeId.startsWith('local-')) {
        return 'local';
      }
      if (activeId === 'custom-endpoint' || activeId.startsWith('custom-')) {
        return 'custom';
      }
    }
    return 'normahub';
  });
  const [apiKeyInput, setApiKeyInput] = useState('');
  const [localKind, setLocalKind] = useState<OobeLocalKind>('local-ollama');
  const [localEndpointUrl, setLocalEndpointUrl] = useState(LOCAL_OLLAMA_DEFAULT_URL);
  const [customEndpointUrl, setCustomEndpointUrl] = useState('');
  const [customProtocol, setCustomProtocol] = useState<OobeCustomProtocol>('chat-completions');
  const [customModelId, setCustomModelId] = useState(snapshot.models.primaryModelId || '');
  const [fetchingModels, setFetchingModels] = useState(false);
  const [connectingProvider, setConnectingProvider] = useState(false);
  const [botTokenInput, setBotTokenInput] = useState('');
  const [connectingBot, setConnectingBot] = useState(false);
  const [optimisticStarting, setOptimisticStarting] = useState(false);
  const [standalonePaused, setStandalonePaused] = useState(false);
  const [computerFlowActive, setComputerFlowActive] = useState(false);
  const [computerError, setComputerError] = useState<string | null>(null);
  const autoChainLockRef = useRef<'starting' | 'whisper' | null>(null);
  const resumingStandaloneRef = useRef<boolean>(false);
  const [stepError, setStepError] = useState<string | null>(null);
  const [justAuthorized, setJustAuthorized] = useState(false);

  const authCopy = useMemo(() => getAuthStatusCopy(snapshot.locale), [snapshot.locale]);
  const connectedAiAccount = useMemo(() => {
    const accounts = snapshot.models.accounts;
    const activeId = snapshot.models.activeProviderId;
    return (
      (activeId ? accounts.find((a) => a.id === activeId && a.connected) : undefined) ??
      accounts.find((a) => a.active && a.connected) ??
      accounts.find((a) => a.connected) ??
      null
    );
  }, [snapshot.models.accounts, snapshot.models.activeProviderId]);

  useEffect(() => {
    if (typeof window === 'undefined') return undefined;
    let timer: number | undefined;
    const onAuthConfirmed = () => {
      setJustAuthorized(true);
      if (timer !== undefined) {
        window.clearTimeout(timer);
      }
      timer = window.setTimeout(() => {
        setJustAuthorized(false);
      }, 3200);
    };
    window.addEventListener(AUTH_CONFIRMED_EVENT, onAuthConfirmed);
    return () => {
      window.removeEventListener(AUTH_CONFIRMED_EVENT, onAuthConfirmed);
      if (timer !== undefined) {
        window.clearTimeout(timer);
      }
    };
  }, []);

  const themeWrapRef = useRef<HTMLDivElement | null>(null);
  const themeOriginRef = useRef<ThemeChangeOrigin | null>(null);

  const stepsNavRef = useRef<HTMLElement | null>(null);
  const stepPillRefs = useRef<Partial<Record<OobeStep, HTMLButtonElement | null>>>({});
  const [stepIndicator, setStepIndicator] = useState<{
    readonly left: number;
    readonly width: number;
    readonly ready: boolean;
  }>({ left: 0, width: 0, ready: false });

  useEffect(() => {
    return () => {
      if (exitTimerRef.current !== null) {
        window.clearTimeout(exitTimerRef.current);
        exitTimerRef.current = null;
      }
    };
  }, []);

  useEffect(() => {
    if (reducedMotion && exitingStep !== null) {
      if (exitTimerRef.current !== null) {
        window.clearTimeout(exitTimerRef.current);
        exitTimerRef.current = null;
      }
      setExitingStep(null);
    }
  }, [reducedMotion, exitingStep]);

  useLayoutEffect(() => {
    const updateIndicator = () => {
      const activeEl = stepPillRefs.current[step];
      if (!activeEl) return;
      const width = activeEl.offsetWidth;
      const left = activeEl.offsetLeft;
      if (width > 0) {
        setStepIndicator({ left, width, ready: true });
      }
    };
    updateIndicator();
    window.addEventListener('resize', updateIndicator);
    return () => {
      window.removeEventListener('resize', updateIndicator);
    };
  }, [step, snapshot.locale, dir]);

  const goToStep = useCallback(
    (nextStep: OobeStep) => {
      if (nextStep === step) return;
      setStepError(null);
      if (exitTimerRef.current !== null) {
        window.clearTimeout(exitTimerRef.current);
        exitTimerRef.current = null;
      }
      const currentIdx = OOBE_STEP_ORDER.indexOf(step);
      const nextIdx = OOBE_STEP_ORDER.indexOf(nextStep);
      setDirection(nextIdx >= currentIdx ? 'forward' : 'backward');

      if (reducedMotion) {
        setExitingStep(null);
        setStep(nextStep);
        return;
      }

      setExitingStep(step);
      setStep(nextStep);
      setTransitionSeq((seq) => seq + 1);
      exitTimerRef.current = window.setTimeout(() => {
        setExitingStep(null);
        exitTimerRef.current = null;
      }, STAGE_TRANSITION_MS);
    },
    [step, reducedMotion],
  );

  const localeOptions = useMemo(
    () =>
      SUPPORTED_LOCALES.map((loc) => ({
        value: loc,
        label: LOCALE_LABELS[loc],
      })),
    [],
  );

  const modelOptions = useMemo(
    () =>
      snapshot.models.availableModels.map((m) => ({
        value: m.id,
        label: m.displayName || m.id,
        detail: m.providerLabel,
      })),
    [snapshot.models.availableModels],
  );

  const resolveProviderId = (choice: OobeProviderChoice): string => {
    if (choice === 'local') return localKind === 'local-lmstudio' ? 'lm-studio' : 'ollama';
    if (choice === 'custom') {
      const customAcc =
        snapshot.models.accounts.find(
          (a) => a.kind === 'custom-endpoint' && (a.connected || a.active),
        ) ?? snapshot.models.accounts.find((a) => a.kind === 'custom-endpoint');
      return customAcc?.id ?? 'custom-endpoint';
    }
    return choice;
  };

  const activeEndpointUrl = selectedProvider === 'custom' ? customEndpointUrl : localEndpointUrl;

  const setActiveEndpointUrl = (nextUrl: string) => {
    if (selectedProvider === 'custom') {
      setCustomEndpointUrl(nextUrl);
    } else {
      setLocalEndpointUrl(nextUrl);
    }
  };

  const handleFetchModels = async (providerId?: string) => {
    const targetId = providerId ?? resolveProviderId(selectedProvider);
    const isTargetConnected = snapshot.models.accounts.some(
      (a) => a.id === targetId && (a.connected || a.active),
    );
    if (!isTargetConnected && selectedProvider !== 'local') {
      setStepError(tr.t('model.unconfigured.desc'));
      return;
    }
    setFetchingModels(true);
    setStepError(null);
    try {
      await runAction((b) => b.fetchProviderModels(targetId));
      pushToast({
        id: `oobe-models-${Date.now()}`,
        tone: 'success',
        text: tr.t('toast.modelsRefreshed'),
      });
    } catch (err) {
      setStepError(err instanceof Error ? err.message : String(err));
    } finally {
      setFetchingModels(false);
    }
  };

  const handleConnectProvider = async () => {
    setConnectingProvider(true);
    setStepError(null);
    try {
      let nextSnap;
      if (
        selectedProvider === 'normahub' ||
        selectedProvider === 'openai' ||
        selectedProvider === 'anthropic' ||
        selectedProvider === 'openrouter'
      ) {
        if (!apiKeyInput.trim()) {
          setStepError(tr.t('model.unconfigured.desc'));
          return;
        }
        nextSnap = await runAction((b) =>
          b.connectApiKeyProvider(selectedProvider, apiKeyInput.trim()),
        );
        setApiKeyInput('');
      } else if (selectedProvider === 'local') {
        nextSnap = await runAction((b) =>
          b.connectLocalProvider(localKind, localEndpointUrl.trim()),
        );
      } else {
        const cleanCustomUrl = isDefaultLocalServerUrl(customEndpointUrl)
          ? ''
          : customEndpointUrl.trim();
        nextSnap = await runAction((b) =>
          b.connectCustomEndpoint({
            displayName: tr.t('oobe.ai.customMeta'),
            baseUrl: cleanCustomUrl,
            protocol: customProtocol,
            modelId: customModelId.trim(),
            apiKey: apiKeyInput.trim(),
          }),
        );
        setApiKeyInput('');
      }
      if (nextSnap.models.primaryModelId) {
        setCustomModelId(nextSnap.models.primaryModelId);
      }
      pushToast({
        id: `oobe-ai-${Date.now()}`,
        tone: 'success',
        text: tr.t('toast.providerConnected'),
      });
    } catch (err) {
      setStepError(err instanceof Error ? err.message : String(err));
    } finally {
      setConnectingProvider(false);
    }
  };

  const handleSaveModel = async (modelId: string) => {
    const trimmed = modelId.trim();
    if (!trimmed) return;
    setStepError(null);
    try {
      await runAction((b) =>
        b.setModelConfig({
          primaryModelId: trimmed,
        }),
      );
      setCustomModelId(trimmed);
      pushToast({
        id: `oobe-model-${Date.now()}`,
        tone: 'success',
        text: tr.t('toast.modelUpdated'),
      });
    } catch (err) {
      setStepError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleConnectBot = async () => {
    if (!botTokenInput.trim()) return;
    setConnectingBot(true);
    setStepError(null);
    try {
      await runAction((b) => b.saveBotToken(botTokenInput.trim()));
      setBotTokenInput('');
      pushToast({
        id: `oobe-bot-${Date.now()}`,
        tone: 'success',
        text: tr.t('toast.telegramUpdated'),
      });
    } catch (err) {
      setStepError(err instanceof Error ? err.message : String(err));
    } finally {
      setConnectingBot(false);
    }
  };

  const whisperAddon = useMemo(
    () => snapshot.plugins.vmAddons.find((a) => a.id === 'whisper'),
    [snapshot.plugins.vmAddons],
  );
  const whisperInstalled = isComponentStrictlyInstalled(
    whisperAddon,
    snapshot.dictation.whisperInstalled,
  );
  const whisperInstalling =
    snapshot.vm.phase === 'InstallingPlugin' ||
    (snapshot.plugins.activeInstall?.addonId === 'whisper' && snapshot.vm.phase === 'Ready');

  const effectiveWhisper = true;

  const [oobeLogsOpen, setOobeLogsOpen] = useState(false);

  useEffect(() => {
    if (snapshot.vm.phase === 'Failed' || Boolean(workspaceSetupError) || Boolean(computerError)) {
      setOobeLogsOpen(true);
    }
  }, [snapshot.vm.phase, workspaceSetupError, computerError]);

  useEffect(() => {
    const vmPhase = snapshot.vm.phase;
    if (
      (vmPhase === 'Ready' && (!effectiveWhisper || whisperInstalled)) ||
      vmPhase === 'Failed' ||
      Boolean(workspaceSetupError) ||
      Boolean(computerError)
    ) {
      setOptimisticStarting(false);
    }
  }, [
    snapshot.vm.phase,
    effectiveWhisper,
    whisperInstalled,
    workspaceSetupError,
    computerError,
  ]);

  const isEffectivePaused =
    workspaceSetupPaused || Boolean(snapshot.provisioning.paused) || standalonePaused;

  useEffect(() => {
    if (
      onStartWorkspaceSetup ||
      !computerFlowActive ||
      computerError ||
      isEffectivePaused ||
      resumingStandaloneRef.current
    ) {
      return;
    }
    const vmPhase = snapshot.vm.phase;
    if (
      vmPhase === 'Stopped' &&
      !snapshot.provisioning.active &&
      autoChainLockRef.current !== 'starting'
    ) {
      autoChainLockRef.current = 'starting';
      void runAction((b) => b.startVm())
        .catch((err: unknown) => {
          setComputerError(err instanceof Error ? err.message : String(err));
          setComputerFlowActive(false);
          setOptimisticStarting(false);
        })
        .finally(() => {
          if (autoChainLockRef.current === 'starting') {
            autoChainLockRef.current = null;
          }
        });
      return;
    }

    if (
      vmPhase === 'Ready' &&
      effectiveWhisper &&
      !whisperInstalled &&
      !whisperInstalling &&
      autoChainLockRef.current !== 'whisper'
    ) {
      autoChainLockRef.current = 'whisper';
      void runAction((b) => b.installPlugin('whisper'))
        .catch((err: unknown) => {
          setComputerError(err instanceof Error ? err.message : String(err));
          setComputerFlowActive(false);
          setOptimisticStarting(false);
        })
        .finally(() => {
          if (autoChainLockRef.current === 'whisper') {
            autoChainLockRef.current = null;
          }
        });
      return;
    }

    if (vmPhase === 'Failed') {
      setComputerFlowActive(false);
      setOptimisticStarting(false);
      setComputerError(
        tOpt(
          'oobe.computer.setupFailed',
          'Workspace setup could not finish. Please check the error and try again.',
        ),
      );
      return;
    }

    if (vmPhase === 'Ready' && (!effectiveWhisper || whisperInstalled)) {
      setComputerFlowActive(false);
      setOptimisticStarting(false);
    }
  }, [
    onStartWorkspaceSetup,
    computerFlowActive,
    computerError,
    isEffectivePaused,
    snapshot.vm.phase,
    snapshot.provisioning.active,
    effectiveWhisper,
    whisperInstalled,
    whisperInstalling,
    runAction,
    tOpt,
  ]);

  const handlePauseComputerSetup = async () => {
    setOptimisticStarting(false);
    setStandalonePaused(true);
    if (onPauseWorkspaceSetup) {
      await onPauseWorkspaceSetup();
      return;
    }
    try {
      await runAction((b) =>
        typeof b.pauseWorkspaceSetup === 'function'
          ? b.pauseWorkspaceSetup()
          : Promise.resolve(snapshot),
      );
    } catch (err) {
      setComputerError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleResumeComputerSetup = async () => {
    if (resumingStandaloneRef.current) return;
    setComputerError(null);
    setStandalonePaused(false);
    setOptimisticStarting(true);
    if (onResumeWorkspaceSetup) {
      await onResumeWorkspaceSetup();
      return;
    }
    resumingStandaloneRef.current = true;
    setComputerFlowActive(true);
    try {
      const nextSnap = await runAction((b) =>
        typeof b.resumeWorkspaceSetup === 'function'
          ? b.resumeWorkspaceSetup()
          : Promise.resolve(snapshot),
      );
      const nextPhase = nextSnap.vm.phase;
      if ((nextPhase === 'NotProvisioned' || nextPhase === 'Failed') && !nextSnap.provisioning.active) {
        resumingStandaloneRef.current = false;
        await runAction((b) => b.startProvisioning());
      } else if (nextPhase === 'Stopped' && !nextSnap.provisioning.active) {
        autoChainLockRef.current = 'starting';
        resumingStandaloneRef.current = false;
        try {
          await runAction((b) => b.startVm());
        } finally {
          autoChainLockRef.current = null;
        }
      } else if (
        nextPhase === 'Ready' &&
        effectiveWhisper &&
        !whisperInstalled &&
        !nextSnap.plugins.activeInstall
      ) {
        autoChainLockRef.current = 'whisper';
        resumingStandaloneRef.current = false;
        try {
          await runAction((b) => b.installPlugin('whisper'));
        } finally {
          autoChainLockRef.current = null;
        }
      } else {
        resumingStandaloneRef.current = false;
      }
    } catch (err) {
      resumingStandaloneRef.current = false;
      autoChainLockRef.current = null;
      setComputerFlowActive(false);
      setOptimisticStarting(false);
      setComputerError(err instanceof Error ? err.message : String(err));
    } finally {
      resumingStandaloneRef.current = false;
    }
  };

  const handleStartComputerSetup = async () => {
    const vmPhase = snapshot.vm.phase;
    if (vmPhase === 'Ready' && (!effectiveWhisper || whisperInstalled)) {
      goToStep('finish');
      return;
    }
    setComputerError(null);
    setStandalonePaused(false);
    setOptimisticStarting(true);

    if (onStartWorkspaceSetup) {
      try {
        await onStartWorkspaceSetup(true);
      } catch (err) {
        setOptimisticStarting(false);
        setComputerError(err instanceof Error ? err.message : String(err));
      }
      return;
    }

    setComputerFlowActive(true);
    try {
      if (vmPhase === 'Stopped') {
        autoChainLockRef.current = 'starting';
        await runAction((b) => b.startVm());
        autoChainLockRef.current = null;
      } else if (vmPhase === 'Ready') {
        if (effectiveWhisper && !whisperInstalled) {
          autoChainLockRef.current = 'whisper';
          await runAction((b) => b.installPlugin('whisper'));
          autoChainLockRef.current = null;
        }
      } else {
        await runAction((b) => b.startProvisioning());
      }
    } catch (err) {
      autoChainLockRef.current = null;
      setComputerFlowActive(false);
      setOptimisticStarting(false);
      setComputerError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleSkip = () => {
    onDismissOobe?.();
    void runAction((b) => b.skipOobe()).catch((err: unknown) => {
      pushToast({
        id: `oobe-skip-err-${Date.now()}`,
        text: err instanceof Error ? err.message : String(err),
        tone: 'error',
      });
    });
  };

  const handleComplete = () => {
    onDismissOobe?.();
    void runAction((b) => b.completeOobe()).catch((err: unknown) => {
      pushToast({
        id: `oobe-complete-err-${Date.now()}`,
        text: err instanceof Error ? err.message : String(err),
        tone: 'error',
      });
    });
  };

  const captureThemePointerOrigin = (
    evt: ReactPointerEvent<HTMLDivElement> | ReactMouseEvent<HTMLDivElement>,
  ) => {
    if (evt.clientX > 0 || evt.clientY > 0) {
      themeOriginRef.current = { x: evt.clientX, y: evt.clientY };
      return;
    }
    const targetEl = (evt.target as HTMLElement | null) ?? themeWrapRef.current;
    if (targetEl) {
      const rect = targetEl.getBoundingClientRect();
      themeOriginRef.current = {
        x: rect.left + rect.width / 2,
        y: rect.top + rect.height / 2,
      };
    }
  };

  const handleThemeSelect = (nextTheme: ThemeMode) => {
    let origin = themeOriginRef.current ?? undefined;
    themeOriginRef.current = null;
    if (!origin && themeWrapRef.current) {
      const rect = themeWrapRef.current.getBoundingClientRect();
      origin = {
        x: rect.left + rect.width / 2,
        y: rect.top + rect.height / 2,
      };
    }
    onThemeChange(nextTheme, origin);
  };

  const skipButtonLabel = tOpt('oobe.skipSetup', tr.t('oobe.skipForNow'));
  const skipStepLabel = tOpt('oobe.skipStep', 'Skip this step');
  const localMetaText = tr.t('oobe.ai.localMeta').replace(/your Mac\/PC/i, 'this computer');
  const mtprotoExt = snapshot.mtproto as ExtendedMtprotoStatus;
  const botFatherExt = snapshot.botFather as ExtendedBotFatherStatus;

  const renderStageContent = (stageStep: OobeStep, isExiting: boolean) => {
    if (stageStep === 'welcome') {
      return (
        <>
          <div className="sen-oobe-hero">
            <div className="sen-oobe-orb-stage">
              <div className="sen-oobe-aurora" aria-hidden="true" />
              <AiParticleOrb mode="idle" size={126} />
            </div>
            <h1 className="sen-oobe-title">{tr.t('oobe.welcome.title')}</h1>
            <p className="sen-oobe-subtitle">{tr.t('oobe.welcome.subtitle')}</p>
          </div>

          <div className="sen-oobe-highlights">
            <div className="sen-oobe-card sen-oobe-feature-card">
              <span className="sen-oobe-icon-badge" aria-hidden="true">
                <SparkleCpuIcon size={18} />
              </span>
              <h2 className="sen-oobe-card-title">{tr.t('oobe.welcome.card1Title')}</h2>
              <p className="sen-oobe-hint">{tr.t('oobe.welcome.card1Desc')}</p>
            </div>
            <div className="sen-oobe-card sen-oobe-feature-card">
              <span className="sen-oobe-icon-badge" aria-hidden="true">
                <ProviderIcon provider="telegram" size={18} />
              </span>
              <h2 className="sen-oobe-card-title">{tr.t('oobe.welcome.card2Title')}</h2>
              <p className="sen-oobe-hint">{tr.t('oobe.welcome.card2Desc')}</p>
            </div>
            <div className="sen-oobe-card sen-oobe-feature-card">
              <span className="sen-oobe-icon-badge" aria-hidden="true">
                <ShieldCheckIcon size={18} />
              </span>
              <h2 className="sen-oobe-card-title">{tr.t('oobe.welcome.card3Title')}</h2>
              <p className="sen-oobe-hint">{tr.t('oobe.welcome.card3Desc')}</p>
            </div>
          </div>

          <div className="sen-oobe-footer">
            <div className="sen-oobe-footer-actions">
              <Button
                variant="primary"
                size="lg"
                icon={<ChevronRightIcon size={14} />}
                disabled={isExiting}
                data-testid={isExiting ? undefined : 'oobe-continue-btn'}
                onClick={() => {
                  goToStep('ai');
                }}
              >
                {tr.t('oobe.welcome.getStarted')}
              </Button>
            </div>
          </div>
        </>
      );
    }

    if (stageStep === 'ai') {
      const showEndpointOptions = selectedProvider === 'local' || selectedProvider === 'custom';
      const showApiKeyRow = selectedProvider !== 'local';

      const providerCards: readonly {
        readonly id: OobeProviderChoice;
        readonly providerIcon: ProviderIconId;
        readonly title: string;
        readonly meta: string;
        readonly badge?: string;
      }[] = [
        {
          id: 'normahub',
          providerIcon: 'normahub',
          title: tr.t('model.provider.normahub'),
          meta: 'normahub.cc',
          badge: tr.t('model.provider.normahubBadge'),
        },
        { id: 'openai', providerIcon: 'openai', title: 'OpenAI', meta: tr.t('oobe.ai.cloudTab') },
        {
          id: 'anthropic',
          providerIcon: 'anthropic',
          title: 'Anthropic',
          meta: tr.t('oobe.ai.cloudTab'),
        },
        {
          id: 'openrouter',
          providerIcon: 'openrouter',
          title: 'OpenRouter',
          meta: tr.t('oobe.ai.cloudTab'),
        },
        {
          id: 'local',
          providerIcon: localKind === 'local-lmstudio' ? 'lmstudio' : 'ollama',
          title: tr.t('oobe.ai.localTab'),
          meta: localMetaText,
        },
        {
          id: 'custom',
          providerIcon: 'custom',
          title: tr.t('oobe.ai.customMeta'),
          meta: 'HTTPS / LAN',
        },
      ];

      return (
        <>
          <div className="sen-oobe-hero">
            <h1 className="sen-oobe-title">{tr.t('oobe.ai.title')}</h1>
            <p className="sen-oobe-subtitle">{tr.t('oobe.ai.subtitle')}</p>
          </div>

          <div className="sen-oobe-card">
            <div className="sen-oobe-provider-grid">
              {providerCards.map((p) => (
                <button
                  key={p.id}
                  type="button"
                  disabled={isExiting}
                  data-provider={p.id}
                  className={`sen-oobe-provider-btn ${selectedProvider === p.id ? 'is-selected' : ''}`}
                  onClick={() => {
                    setSelectedProvider(p.id);
                    setStepError(null);
                    if (p.id === 'local' && !localEndpointUrl.trim()) {
                      setLocalEndpointUrl(
                        localKind === 'local-ollama'
                          ? LOCAL_OLLAMA_DEFAULT_URL
                          : LOCAL_LMSTUDIO_DEFAULT_URL,
                      );
                    } else if (p.id === 'custom' && isDefaultLocalServerUrl(customEndpointUrl)) {
                      setCustomEndpointUrl('');
                    }
                  }}
                >
                  <span className="sen-oobe-provider-head">
                    <span className="sen-oobe-provider-badge" aria-hidden="true">
                      <ProviderIcon provider={p.providerIcon} size={17} />
                    </span>
                    {p.badge ? (
                      <Badge tone="healthy" data-testid="normahub-discounts-badge">
                        {p.badge}
                      </Badge>
                    ) : null}
                  </span>
                  <span className="sen-oobe-provider-title">{p.title}</span>
                  <span className="sen-oobe-provider-meta">{p.meta}</span>
                </button>
              ))}
            </div>

            <div
              className={`sen-oobe-collapse ${showEndpointOptions ? 'is-open' : ''}`}
              data-open={showEndpointOptions ? 'true' : 'false'}
              aria-hidden={!showEndpointOptions}
            >
              <div className="sen-oobe-collapse-inner">
                <div className="sen-oobe-field-row">
                  {selectedProvider === 'local' ? (
                    <SegmentedControl
                      ariaLabel={tr.t('oobe.ai.localTab')}
                      value={localKind}
                      options={[
                        {
                          value: 'local-ollama',
                          label: 'Ollama',
                          icon: <ProviderIcon provider="ollama" size={14} />,
                          disabled: !showEndpointOptions || isExiting,
                        },
                        {
                          value: 'local-lmstudio',
                          label: 'LM Studio',
                          icon: <ProviderIcon provider="lmstudio" size={14} />,
                          disabled: !showEndpointOptions || isExiting,
                        },
                      ]}
                      onChange={(kind) => {
                        setStepError(null);
                        setLocalKind(kind);
                        setLocalEndpointUrl(
                          kind === 'local-ollama'
                            ? LOCAL_OLLAMA_DEFAULT_URL
                            : LOCAL_LMSTUDIO_DEFAULT_URL,
                        );
                      }}
                    />
                  ) : (
                    <SegmentedControl
                      ariaLabel={tr.t('oobe.ai.customMeta')}
                      value={customProtocol}
                      options={[
                        {
                          value: 'chat-completions',
                          label: 'Chat Completions',
                          disabled: !showEndpointOptions || isExiting,
                        },
                        {
                          value: 'responses',
                          label: 'Responses',
                          disabled: !showEndpointOptions || isExiting,
                        },
                      ]}
                      onChange={(proto) => {
                        setStepError(null);
                        setCustomProtocol(proto);
                      }}
                    />
                  )}
                  <div className="sen-oobe-field-grow">
                    <TextInput
                      dir="ltr"
                      mono
                      disabled={!showEndpointOptions || isExiting}
                      ariaLabel={
                        selectedProvider === 'custom'
                          ? CUSTOM_URL_PLACEHOLDER
                          : tr.t('oobe.ai.endpointPlaceholder')
                      }
                      placeholder={
                        selectedProvider === 'custom'
                          ? CUSTOM_URL_PLACEHOLDER
                          : tr.t('oobe.ai.endpointPlaceholder')
                      }
                      value={activeEndpointUrl}
                      onChange={setActiveEndpointUrl}
                    />
                  </div>
                  {!showApiKeyRow ? (
                    <Button
                      variant="primary"
                      icon={<LinkIcon size={14} />}
                      disabled={connectingProvider || isExiting}
                      onClick={() => void handleConnectProvider()}
                    >
                      {connectingProvider ? tr.t('model.discovery.loading') : tr.t('common.connect')}
                    </Button>
                  ) : null}
                </div>
              </div>
            </div>

            {connectedAiAccount ? (
              <div
                className={[
                  'sen-oobe-auth-banner',
                  justAuthorized ? 'is-just-authorized' : '',
                ]
                  .filter(Boolean)
                  .join(' ')}
                role="status"
                data-testid="oobe-auth-connected-banner"
              >
                <span className="sen-oobe-auth-banner-check" aria-hidden="true">
                  <CheckCircleIcon size={17} />
                </span>
                <span className="sen-oobe-auth-banner-icon" aria-hidden="true">
                  <ProviderIcon
                    provider={resolveAuthProviderIcon(
                      connectedAiAccount.kind || connectedAiAccount.id,
                    )}
                    size={16}
                  />
                </span>
                <div className="sen-oobe-auth-banner-copy">
                  <div className="sen-oobe-auth-banner-title">
                    <span>
                      {connectedAiAccount.authMethod === 'oauth-pkce'
                        ? authCopy.authorizedWith
                        : authCopy.connectedWith}
                      : {connectedAiAccount.displayName}
                    </span>
                    <span className="sen-oobe-auth-banner-method">
                      {authCopy.methodLabels[connectedAiAccount.authMethod]}
                    </span>
                  </div>
                  <div className="sen-oobe-auth-banner-meta">
                    {connectedAiAccount.maskedCredential ? (
                      <>
                        <bdi dir="ltr" className="sen-oobe-auth-banner-cred">
                          {connectedAiAccount.maskedCredential}
                        </bdi>
                        <span aria-hidden="true">·</span>
                      </>
                    ) : null}
                    <span>{authCopy.readyHint}</span>
                  </div>
                </div>
              </div>
            ) : null}

            {selectedProvider === 'normahub' ? (
              <div className="sen-oobe-normahub-oauth-row">
                <Button
                  variant={connectedAiAccount?.id === 'normahub' ? 'secondary' : 'primary'}
                  icon={<GlobeIcon size={14} />}
                  disabled={connectingProvider || isExiting}
                  data-testid="oobe-normahub-oauth-btn"
                  onClick={() => {
                    setStepError(null);
                    void runAction((b) => b.startNormahubOAuth()).catch((err: unknown) => {
                      setStepError(err instanceof Error ? err.message : String(err));
                    });
                  }}
                >
                  {connectedAiAccount?.id === 'normahub'
                    ? authCopy.reconnectOAuth
                    : `${tr.t('home.setup.signInInline')} (OAuth)`}
                </Button>
                <Button
                  variant="secondary"
                  icon={<ExternalLinkIcon size={14} />}
                  disabled={isExiting}
                  onClick={() => {
                    void bridge.openExternalUrl('https://normahub.cc/dashboard/').catch(() => undefined);
                  }}
                >
                  {tr.t('model.action.getKey')}
                </Button>
                {snapshot.models.oauthPending ? (
                  <Button
                    size="sm"
                    variant="ghost"
                    disabled={isExiting}
                    onClick={() => {
                      void runAction((b) => b.cancelOAuth()).catch(() => undefined);
                    }}
                  >
                    {tr.t('model.action.cancelSignIn')}
                  </Button>
                ) : null}
              </div>
            ) : null}

            {showApiKeyRow ? (
              <div className="sen-oobe-field-row">
                <div className="sen-oobe-field-grow">
                  <SecretInput
                    ariaLabel={tr.t('oobe.ai.apiKeyPlaceholder')}
                    placeholder={
                      selectedProvider === 'normahub'
                        ? 'nr_hub_...'
                        : tr.t('oobe.ai.apiKeyPlaceholder')
                    }
                    value={apiKeyInput}
                    disabled={isExiting}
                    onChange={setApiKeyInput}
                  />
                </div>
                <Button
                  variant={selectedProvider === 'normahub' ? 'secondary' : 'primary'}
                  icon={<LinkIcon size={14} />}
                  disabled={connectingProvider || isExiting}
                  onClick={() => void handleConnectProvider()}
                >
                  {connectingProvider ? tr.t('model.discovery.loading') : tr.t('common.connect')}
                </Button>
              </div>
            ) : null}

            <div className="sen-oobe-models-panel">
              <div className="sen-oobe-panel-header">
                <span className="sen-oobe-panel-title">{tr.t('oobe.ai.modelsSection')}</span>
                <Button
                  size="sm"
                  variant="secondary"
                  icon={<RefreshIcon size={13} />}
                  disabled={fetchingModels || isExiting}
                  onClick={() => void handleFetchModels()}
                >
                  {fetchingModels ? tr.t('model.discovery.loading') : tr.t('model.discovery.refresh')}
                </Button>
              </div>

              {modelOptions.length > 0 ? (
                <div className="sen-oobe-field-row">
                  <div className="sen-oobe-field-grow">
                    <SelectMenu
                      ariaLabel={tr.t('oobe.ai.chooseModel')}
                      searchable
                      disabled={isExiting}
                      options={modelOptions}
                      value={snapshot.models.primaryModelId || modelOptions[0]?.value || ''}
                      onChange={(id) => void handleSaveModel(id)}
                    />
                  </div>
                </div>
              ) : (
                <p className="sen-oobe-hint">{tr.t('model.discovery.empty')}</p>
              )}

              <div className="sen-oobe-field-row">
                <div className="sen-oobe-field-grow">
                  <TextInput
                    dir="ltr"
                    mono
                    disabled={isExiting}
                    ariaLabel={tr.t('model.discovery.customPlaceholder')}
                    placeholder={tr.t('model.discovery.customPlaceholder')}
                    value={customModelId}
                    onChange={setCustomModelId}
                  />
                </div>
                <Button
                  size="sm"
                  variant="secondary"
                  disabled={!customModelId.trim() || isExiting}
                  onClick={() => void handleSaveModel(customModelId)}
                >
                  {tr.t('model.discovery.applyCustom')}
                </Button>
              </div>
            </div>

            {(() => {
              const targetId = resolveProviderId(selectedProvider);
              const isSelectedConnected = snapshot.models.accounts.some(
                (a) => a.id === targetId && (a.connected || a.active),
              );
              const rawFetchErr = snapshot.models.modelsFetchError ?? null;
              const isUnconfiguredCredErr =
                rawFetchErr !== null && /no active ai provider credential configured/i.test(rawFetchErr);
              const fetchErr = isSelectedConnected && !isUnconfiguredCredErr ? rawFetchErr : null;
              const aiError = stepError ?? fetchErr;
              return aiError ? (
                <div className="sen-oobe-error" role="alert">
                  {aiError}
                </div>
              ) : null;
            })()}
          </div>

          <div className="sen-oobe-footer">
            <Button
              variant="secondary"
              icon={<ChevronLeftIcon size={14} />}
              disabled={isExiting}
              onClick={() => {
                goToStep('welcome');
              }}
            >
              {tr.t('common.back')}
            </Button>
            <div className="sen-oobe-footer-actions">
              {!(
                snapshot.models.activeProviderId ||
                snapshot.models.primaryModelId ||
                snapshot.models.accounts.some((a) => a.connected || a.active)
              ) ? (
                <Button
                  variant="ghost"
                  disabled={isExiting}
                  data-testid={isExiting ? undefined : 'oobe-skip-step-ai'}
                  onClick={() => {
                    setStepError(null);
                    goToStep('telegram');
                  }}
                >
                  {skipStepLabel}
                </Button>
              ) : null}
              <Button
                variant="primary"
                icon={<ChevronRightIcon size={14} />}
                disabled={isExiting}
                onClick={() => {
                  goToStep('telegram');
                }}
              >
                {tr.t('common.continue')}
              </Button>
            </div>
          </div>
        </>
      );
    }

    if (stageStep === 'telegram') {
      const botError = stepError ?? snapshot.botFather.lastError;
      const isRu = snapshot.locale === 'ru';
      const cleanBotUsername = snapshot.botFather.botUsername
        ? snapshot.botFather.botUsername.replace(/^@+/, '')
        : '';
      const oobePairCommand = snapshot.botFather.pairingCode
        ? `/pair ${snapshot.botFather.pairingCode}`
        : '';
      const oobeBotDeepLink =
        cleanBotUsername && snapshot.botFather.pairingCode
          ? `https://t.me/${cleanBotUsername}?start=${encodeURIComponent(snapshot.botFather.pairingCode)}`
          : null;
      return (
        <>
          <div className="sen-oobe-hero">
            <h1 className="sen-oobe-title">{tr.t('oobe.telegram.title')}</h1>
            <p className="sen-oobe-subtitle">{tr.t('oobe.telegram.subtitle')}</p>
          </div>

          <div className="sen-oobe-two-col">
            <div className="sen-oobe-card">
              <div className="sen-oobe-panel-header">
                <div style={{ display: 'inline-flex', alignItems: 'center', gap: 10 }}>
                  <span className="sen-oobe-icon-badge" aria-hidden="true">
                    <ProviderIcon provider="telegram" size={17} />
                  </span>
                  <strong className="sen-oobe-card-title">{tr.t('oobe.telegram.botTitle')}</strong>
                </div>
                <Badge tone={snapshot.botFather.tokenConfigured ? 'healthy' : 'neutral'}>
                  {snapshot.botFather.tokenConfigured
                    ? `@${cleanBotUsername || 'bot'}`
                    : tr.t('common.optional')}
                </Badge>
              </div>
              <div className="sen-oobe-card-body">
                <p className="sen-oobe-hint">{tr.t('oobe.telegram.botDesc')}</p>

                <div className="sen-oobe-guide">
                  <div className="sen-oobe-guide-step">
                    <span className="sen-oobe-guide-num" aria-hidden="true">1</span>
                    <span>
                      {tOpt(
                        'oobe.telegram.botGuideStep1',
                        'Open @BotFather in Telegram and send /newbot',
                      )}
                    </span>
                  </div>
                  <div className="sen-oobe-guide-step">
                    <span className="sen-oobe-guide-num" aria-hidden="true">2</span>
                    <span>
                      {tOpt(
                        'oobe.telegram.botGuideStep2',
                        'Copy the token and paste it below to connect',
                      )}
                    </span>
                  </div>
                </div>

                {connectingBot ? (
                  <div
                    className="sen-bot-skeleton-card sen-bot-skeleton-card--compact"
                    aria-busy="true"
                    role="status"
                    data-testid="oobe-bot-loading-skeleton"
                  >
                    <div className="sen-bot-skel-row">
                      <div className="sen-bot-skel-avatar" aria-hidden="true" />
                      <div className="sen-bot-skel-lines" aria-hidden="true">
                        <div className="sen-bot-skel-line" />
                        <div className="sen-bot-skel-line sen-bot-skel-line--short" />
                      </div>
                    </div>
                    <div className="sen-bot-skel-status">
                      {isRu
                        ? 'Проверяем токен и загружаем профиль бота…'
                        : 'Verifying token & loading bot profile…'}
                    </div>
                  </div>
                ) : null}

                {!connectingBot &&
                oobePairCommand &&
                snapshot.botFather.pairingSeal !== 'Paired' ? (
                  <div className="sen-pairing-code-box" style={{ padding: '10px 12px', gap: 8 }}>
                    <div style={{ display: 'flex', flexDirection: 'column', gap: 4, minWidth: 0 }}>
                      <span style={{ fontSize: 11.5, color: 'var(--text-secondary)' }}>
                        {isRu
                          ? 'Отправь эту команду боту в Telegram:'
                          : 'Send this command to your bot in Telegram:'}
                      </span>
                      <bdi
                        dir="ltr"
                        className="sen-pairing-code-value"
                        style={{ fontSize: 16 }}
                        data-testid="oobe-bot-pairing-code"
                      >
                        {oobePairCommand}
                      </bdi>
                    </div>
                    <div style={{ display: 'inline-flex', gap: 6, flexWrap: 'wrap' }}>
                      {oobeBotDeepLink ? (
                        <Button
                          variant="primary"
                          size="sm"
                          icon={<ExternalLinkIcon size={13} />}
                          disabled={isExiting}
                          data-testid="oobe-bot-open-telegram-link"
                          onClick={() => {
                            void bridge.openExternalUrl(oobeBotDeepLink).catch(() => undefined);
                          }}
                        >
                          {isRu ? `Открыть @${cleanBotUsername}` : `Open @${cleanBotUsername}`}
                        </Button>
                      ) : null}
                      <Button
                        size="sm"
                        icon={<CopyIcon size={13} />}
                        disabled={isExiting}
                        onClick={() => {
                          const clip =
                            typeof navigator !== 'undefined'
                              ? (navigator.clipboard as Clipboard | undefined)
                              : undefined;
                          if (clip) {
                            void clip.writeText(oobePairCommand).catch(() => undefined);
                          }
                          pushToast({
                            id: `oobe-copy-pair-${Date.now()}`,
                            text: `${tr.t('common.copied')}: ${oobePairCommand}`,
                            tone: 'success',
                          });
                        }}
                      >
                        {tr.t('common.copy')}
                      </Button>
                    </div>
                  </div>
                ) : null}

                {botError ? (
                  <div className="sen-oobe-error" role="alert">
                    {botError}
                  </div>
                ) : null}
              </div>

              <div className="sen-oobe-card-footer">
                <div
                  className="sen-oobe-field-row"
                  style={isExiting ? { pointerEvents: 'none' } : undefined}
                >
                  <div className="sen-oobe-field-grow">
                    <SecretInput
                      ariaLabel={tr.t('oobe.telegram.botTitle')}
                      placeholder={tr.t('messaging.bot.tokenPlaceholder')}
                      value={botTokenInput}
                      disabled={connectingBot || isExiting}
                      onChange={setBotTokenInput}
                    />
                  </div>
                  <Button
                    variant="primary"
                    size="sm"
                    icon={
                      connectingBot ? (
                        <span className="sen-bot-spinner" aria-hidden="true" />
                      ) : (
                        <LinkIcon size={14} />
                      )
                    }
                    disabled={connectingBot || !botTokenInput.trim() || isExiting}
                    onClick={() => void handleConnectBot()}
                  >
                    {connectingBot
                      ? isRu
                        ? 'Подключаем…'
                        : 'Connecting…'
                      : tr.t('common.connect')}
                  </Button>
                </div>
              </div>
            </div>

            <div className="sen-oobe-card">
              <div className="sen-oobe-panel-header">
                <div style={{ display: 'inline-flex', alignItems: 'center', gap: 10 }}>
                  <span className="sen-oobe-icon-badge" aria-hidden="true">
                    <ProviderIcon provider="telegram" size={17} />
                  </span>
                  <strong className="sen-oobe-card-title">
                    {tr.t('oobe.telegram.personalTitle')}
                  </strong>
                </div>
                <Badge tone={snapshot.mtproto.authStep === 'connected' ? 'healthy' : 'neutral'}>
                  {snapshot.mtproto.authStep === 'connected'
                    ? (mtprotoExt.displayName ?? snapshot.mtproto.accountLabel ?? tr.t('common.done'))
                    : tr.t('common.optional')}
                </Badge>
              </div>
              <div className="sen-oobe-card-body">
                <p className="sen-oobe-hint">{tr.t('oobe.telegram.personalDesc')}</p>
                {isExiting ? null : <MtprotoAuthFlow compact />}
              </div>
            </div>
          </div>

          <div className="sen-oobe-footer">
            <Button
              variant="secondary"
              icon={<ChevronLeftIcon size={14} />}
              disabled={isExiting}
              onClick={() => {
                goToStep('ai');
              }}
            >
              {tr.t('common.back')}
            </Button>
            <div className="sen-oobe-footer-actions">
              {!snapshot.botFather.tokenConfigured &&
              snapshot.mtproto.authStep !== 'connected' ? (
                <Button
                  variant="ghost"
                  disabled={isExiting}
                  data-testid={isExiting ? undefined : 'oobe-skip-step-telegram'}
                  onClick={() => {
                    setStepError(null);
                    goToStep('computer');
                  }}
                >
                  {skipStepLabel}
                </Button>
              ) : null}
              <Button
                variant="primary"
                icon={<ChevronRightIcon size={14} />}
                disabled={isExiting}
                onClick={() => {
                  goToStep('computer');
                }}
              >
                {tr.t('common.continue')}
              </Button>
            </div>
          </div>
        </>
      );
    }

    if (stageStep === 'computer') {
      const vmPhase = snapshot.vm.phase;
      const isProvisioning = vmPhase === 'Provisioning' || snapshot.provisioning.active;
      const isStarting = vmPhase === 'Starting';
      const isBusy = isProvisioning || isStarting || whisperInstalling;
      const vmDownloadError = extractWorkspaceErrorFromSnapshot(snapshot);
      const whisperFailedError =
        !whisperInstalled && !whisperInstalling ? (whisperAddon?.backoffNote ?? null) : null;
      const effectiveError =
        workspaceSetupError ?? computerError ?? vmDownloadError ?? whisperFailedError;
      const hasFailure = vmPhase === 'Failed' || Boolean(effectiveError);
      const workspaceReady = vmPhase === 'Ready' && (!effectiveWhisper || whisperInstalled);
      const isSetupPaused = !workspaceReady && !hasFailure && isEffectivePaused;
      const isSetupRunning =
        !hasFailure &&
        !workspaceReady &&
        !isSetupPaused &&
        (optimisticStarting || workspaceSetupActive || isBusy);

      const doctorVm = snapshot.setupDoctor.find((d) => d.index === 2);
      const doctorHost = snapshot.setupDoctor.find((d) => d.index === 3);
      const freeGb =
        snapshot.vm.storage.freeBytes > 0
          ? Math.max(1, Math.round(snapshot.vm.storage.freeBytes / (1024 * 1024 * 1024)))
          : null;

      let progressRatio = 0;
      if (workspaceReady) {
        progressRatio = 1;
      } else if (isProvisioning || (isSetupPaused && snapshot.provisioning.progressFraction > 0)) {
        const base = Math.max(0, Math.min(1, snapshot.provisioning.progressFraction));
        progressRatio = base > 0 ? (effectiveWhisper ? base * 0.7 : base * 0.85) : 0;
      } else if (isStarting) {
        progressRatio = effectiveWhisper ? 0.78 : 0.92;
      } else if (whisperInstalling) {
        const pct = Math.max(0, Math.min(100, snapshot.plugins.activeInstall?.progressPercent ?? 0));
        progressRatio = 0.8 + (pct / 100) * 0.2;
      } else if (vmPhase === 'Stopped') {
        progressRatio = effectiveWhisper ? 0.7 : 0.85;
      } else if (vmPhase === 'Ready') {
        progressRatio = 0.8;
      }

      const isIndeterminate =
        isSetupRunning &&
        snapshot.provisioning.progressFraction <= 0 &&
        !isStarting &&
        !whisperInstalling;

      const showProgressPanel =
        optimisticStarting ||
        workspaceSetupActive ||
        isSetupPaused ||
        isBusy ||
        progressRatio > 0 ||
        hasFailure;

      const downloadDone =
        vmPhase !== 'NotProvisioned' &&
        vmPhase !== 'Failed' &&
        (!isProvisioning || snapshot.provisioning.currentStep > 2);
      const downloadActive =
        !isSetupPaused &&
        ((isProvisioning && snapshot.provisioning.currentStep <= 2) || isIndeterminate);
      const downloadPaused =
        isSetupPaused &&
        !downloadDone &&
        (vmPhase === 'NotProvisioned' || snapshot.provisioning.currentStep <= 2);

      const createDone =
        vmPhase === 'Stopped' ||
        vmPhase === 'Starting' ||
        vmPhase === 'InstallingPlugin' ||
        vmPhase === 'Ready';
      const createActive =
        !isSetupPaused && isProvisioning && snapshot.provisioning.currentStep > 2;
      const createPaused =
        isSetupPaused &&
        !createDone &&
        downloadDone &&
        (snapshot.provisioning.pausedStage === 'provisioning' || isProvisioning);

      const hermesDone = vmPhase === 'Ready' || vmPhase === 'InstallingPlugin';
      const hermesActive = !isSetupPaused && isStarting;
      const hermesPaused = isSetupPaused && !hermesDone && createDone;

      const whisperDone = whisperInstalled;
      const whisperActive = !isSetupPaused && whisperInstalling;
      const whisperPaused =
        isSetupPaused &&
        !whisperDone &&
        hermesDone &&
        (snapshot.provisioning.pausedStage === 'installing-plugin' ||
          whisperInstalling ||
          effectiveWhisper);

      const checklist: readonly {
        readonly id: string;
        readonly label: string;
        readonly done: boolean;
        readonly active: boolean;
        readonly paused: boolean;
        readonly error?: boolean;
      }[] = [
        {
          id: 'download',
          label: tOpt('oobe.computer.stageDownload', 'Downloading system image'),
          done: downloadDone,
          active: downloadActive,
          paused: downloadPaused,
          error: vmPhase === 'Failed' && !downloadDone,
        },
        {
          id: 'create',
          label: tOpt('oobe.computer.stageCreate', 'Creating workspace'),
          done: createDone,
          active: createActive,
          paused: createPaused,
          error: vmPhase === 'Failed' && downloadDone && !createDone,
        },
        {
          id: 'hermes',
          label: tOpt('oobe.computer.stageHermes', 'Starting Hermes AI'),
          done: hermesDone,
          active: hermesActive,
          paused: hermesPaused,
          error: vmPhase === 'Failed' && createDone && !hermesDone,
        },
        ...(effectiveWhisper
          ? [
              {
                id: 'whisper',
                label: tOpt('oobe.computer.stageWhisper', 'Installing Voice Dictation'),
                done: whisperDone,
                active: whisperActive,
                paused: whisperPaused,
                error: Boolean(whisperFailedError),
              },
            ]
          : []),
        {
          id: 'ready',
          label: tOpt('oobe.computer.stageReady', 'Ready!'),
          done: workspaceReady,
          active: false,
          paused: false,
        },
      ];

      const ctaLabel = workspaceReady
        ? tr.t('common.continue')
        : isSetupRunning
          ? tOpt('oobe.computer.settingUpBtn', 'Setting up…')
          : hasFailure
            ? tOpt('oobe.computer.retry', tr.t('common.retry'))
            : vmPhase === 'Stopped'
              ? tOpt('oobe.computer.startWorkspace', 'Start Workspace')
              : vmPhase === 'Ready'
                ? tOpt('oobe.computer.installWhisperBtn', 'Install Voice Dictation')
                : tOpt('oobe.computer.createAndInstall', 'Create & Install Everything');

      const ctaIcon = workspaceReady ? (
        <ChevronRightIcon size={14} />
      ) : isSetupRunning ? (
        <RefreshIcon size={14} />
      ) : hasFailure ? (
        <RefreshIcon size={14} />
      ) : vmPhase === 'Stopped' ? (
        <PlayIcon size={14} />
      ) : (
        <UpdatesDownloadIcon size={15} />
      );

      return (
        <>
          <div className="sen-oobe-hero">
            <h1 className="sen-oobe-title">
              {tOpt('oobe.computer.title', 'Set Up Your Workspace')}
            </h1>
            <p className="sen-oobe-subtitle">
              {tOpt(
                'oobe.computer.subtitle',
                'Dictator runs your assistant and local tools inside a private workspace on this computer.',
              )}
            </p>
          </div>

          <div className="sen-oobe-card sen-oobe-computer-card">
            <div className="sen-oobe-panel-header">
              <div style={{ display: 'inline-flex', alignItems: 'center', gap: 10 }}>
                <span className="sen-oobe-icon-badge" aria-hidden="true">
                  <ComputerVmIcon size={18} />
                </span>
                <strong className="sen-oobe-card-title">
                  {tOpt('oobe.computer.cardTitle', 'Workspace Components')}
                </strong>
              </div>
              <Badge
                tone={
                  workspaceReady
                    ? 'healthy'
                    : isSetupPaused
                      ? 'warning'
                      : vmPhase === 'Failed'
                        ? 'destructive'
                        : 'neutral'
                }
              >
                {workspaceReady
                  ? tOpt('oobe.computer.workspaceReady', 'Workspace Ready')
                  : isSetupPaused
                    ? tOpt('oobe.computer.pausedBadge', 'Paused')
                    : formatVmPhase(vmPhase)}
              </Badge>
            </div>

            <div
              className="sen-oobe-computer-preflight"
              style={{ display: 'flex', flexWrap: 'wrap', gap: 8 }}
            >
              <Badge
                tone={
                  doctorHost?.status === 'needs-human'
                    ? 'warning'
                    : doctorVm?.status === 'done' || doctorHost?.status === 'done'
                      ? 'healthy'
                      : 'neutral'
                }
              >
                <span style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
                  {doctorHost?.status === 'needs-human' ? (
                    <WarningTriangleIcon size={13} />
                  ) : (
                    <CheckCircleIcon size={13} />
                  )}
                  <span>
                    {doctorHost?.status === 'needs-human'
                      ? tOpt('oobe.computer.preflightAttention', 'Check host setup')
                      : tOpt('oobe.computer.preflightReady', 'Virtualization ready')}
                  </span>
                </span>
              </Badge>
              <Badge tone="neutral">
                <span style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
                  <HardDriveIcon size={13} />
                  <span>
                    {freeGb !== null
                      ? snapshot.locale === 'ru'
                        ? `${freeGb} ГБ свободно · ${snapshot.vm.diskGb} ГБ рабочая среда`
                        : `${freeGb} GB free · ${snapshot.vm.diskGb} GB workspace`
                      : snapshot.locale === 'ru'
                        ? `${snapshot.vm.diskGb} ГБ рабочая среда`
                        : `${snapshot.vm.diskGb} GB workspace`}
                  </span>
                </span>
              </Badge>
            </div>

            <div
              className="sen-oobe-computer-rows"
              style={{ display: 'flex', flexDirection: 'column', gap: 10 }}
            >
              <div
                className="sen-oobe-computer-row"
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  justifyContent: 'space-between',
                  gap: 12,
                  padding: '10px 12px',
                  borderRadius: 12,
                  backgroundColor: 'var(--surface-well, #ececec)',
                  border: '1px solid var(--border-hairline, #e4e4e4)',
                }}
              >
                <div style={{ display: 'flex', alignItems: 'center', gap: 10, minWidth: 0 }}>
                  <span className="sen-oobe-summary-icon" aria-hidden="true">
                    <ComputerVmIcon size={15} />
                  </span>
                  <div style={{ minWidth: 0 }}>
                    <div style={{ fontSize: 13.5, fontWeight: 600 }}>
                      {tOpt('oobe.computer.workspaceTitle', 'Isolated Workspace (Debian Linux VM)')}
                    </div>
                    <div className="sen-oobe-hint" style={{ fontSize: 12 }}>
                      {tOpt(
                        'oobe.computer.workspaceDesc',
                        'Safe sandboxed desktop and terminal for your assistant.',
                      )}
                    </div>
                  </div>
                </div>
                {vmPhase === 'Failed' ? (
                  <Badge tone="destructive" data-testid="oobe-workspace-failed-badge">
                    {snapshot.locale === 'ru' ? 'Не скачалось' : 'Download failed'}
                  </Badge>
                ) : (
                  <Badge tone="healthy">
                    <span style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}>
                      <CheckCircleIcon size={12} />
                      <span>{tOpt('oobe.computer.includedBadge', 'Included')}</span>
                    </span>
                  </Badge>
                )}
              </div>

              <div
                className="sen-oobe-computer-row"
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  justifyContent: 'space-between',
                  gap: 12,
                  padding: '10px 12px',
                  borderRadius: 12,
                  backgroundColor: 'var(--surface-well, #ececec)',
                  border: '1px solid var(--border-hairline, #e4e4e4)',
                }}
              >
                <div style={{ display: 'flex', alignItems: 'center', gap: 10, minWidth: 0 }}>
                  <span className="sen-oobe-summary-icon" aria-hidden="true">
                    <SparkleCpuIcon size={15} />
                  </span>
                  <div style={{ minWidth: 0 }}>
                    <div style={{ fontSize: 13.5, fontWeight: 600 }}>
                      {tOpt('oobe.computer.hermesTitle', 'Hermes AI Agent & Bridge')}
                    </div>
                    <div className="sen-oobe-hint" style={{ fontSize: 12 }}>
                      {tOpt(
                        'oobe.computer.hermesDesc',
                        'Automatically installed on first startup.',
                      )}
                    </div>
                  </div>
                </div>
                <Badge tone="healthy">
                  <span style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}>
                    <CheckCircleIcon size={12} />
                    <span>{tOpt('oobe.computer.includedBadge', 'Included')}</span>
                  </span>
                </Badge>
              </div>

              <div
                className="sen-oobe-computer-row"
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  justifyContent: 'space-between',
                  gap: 12,
                  padding: '10px 12px',
                  borderRadius: 12,
                  backgroundColor: 'var(--surface-well, #ececec)',
                  border: '1px solid var(--border-hairline, #e4e4e4)',
                }}
              >
                <div style={{ display: 'flex', alignItems: 'center', gap: 10, minWidth: 0 }}>
                  <span className="sen-oobe-summary-icon" aria-hidden="true">
                    <MicIcon size={15} />
                  </span>
                  <div style={{ minWidth: 0 }}>
                    <div style={{ fontSize: 13.5, fontWeight: 600 }}>
                      {tOpt('oobe.computer.whisperTitle', 'Local Voice Dictation (Whisper)')}
                    </div>
                    <div className="sen-oobe-hint" style={{ fontSize: 12 }}>
                      {tOpt(
                        'oobe.computer.whisperDesc',
                        'Private offline speech recognition right on your computer.',
                      )}
                    </div>
                  </div>
                </div>
                {whisperFailedError ? (
                  <Badge tone="destructive" data-testid="oobe-whisper-failed-badge">
                    {snapshot.locale === 'ru' ? 'Не скачалось' : 'Download failed'}
                  </Badge>
                ) : (
                  <Badge tone="healthy">
                    <span style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}>
                      <CheckCircleIcon size={12} />
                      <span>{tOpt('oobe.computer.includedBadge', 'Included')}</span>
                    </span>
                  </Badge>
                )}
              </div>
            </div>

            <div
              className={`sen-oobe-progress-collapse ${showProgressPanel ? 'is-open' : ''}`}
              data-open={showProgressPanel ? 'true' : 'false'}
              aria-hidden={!showProgressPanel}
            >
              <div className="sen-oobe-progress-collapse-inner sen-oobe-collapse-inner">
                <div
                  className="sen-oobe-progress-wrap sen-oobe-computer-progress"
                  data-testid="oobe-computer-progress"
                >
                  <div
                    style={{
                      display: 'flex',
                      alignItems: 'center',
                      justifyContent: 'space-between',
                      gap: 8,
                      fontSize: 12.5,
                      fontWeight: 600,
                    }}
                  >
                    <span>
                      {isSetupPaused
                        ? tOpt('oobe.computer.pausedHint', 'Workspace setup paused (progress saved)')
                        : isIndeterminate
                          ? tOpt(
                              'oobe.computer.startingPreparing',
                              'Starting workspace setup — preparing download…',
                            )
                          : isProvisioning && snapshot.provisioning.currentLabel
                            ? snapshot.provisioning.currentLabel
                            : vmPhase === 'Starting' && snapshot.vm.bootStageLabel
                              ? snapshot.vm.bootStageLabel
                              : whisperInstalling && snapshot.plugins.activeInstall
                                ? `${snapshot.plugins.activeInstall.addonName}: ${snapshot.plugins.activeInstall.stageName}`
                                : formatVmPhase(vmPhase)}
                    </span>
                    <span style={{ fontVariantNumeric: 'tabular-nums' }}>
                      {isIndeterminate ? '…' : `${Math.round(progressRatio * 100)}%`}
                    </span>
                  </div>

                  <div
                    className="sen-oobe-progress-track sen-oobe-computer-progress-track"
                    role="progressbar"
                    aria-valuemin={0}
                    aria-valuemax={100}
                    aria-valuenow={isIndeterminate ? undefined : Math.round(progressRatio * 100)}
                  >
                    {isIndeterminate ? (
                      <div
                        className="sen-oobe-indeterminate-bar"
                        data-testid="oobe-computer-indeterminate"
                      />
                    ) : (
                      <div
                        className="sen-oobe-progress-fill sen-oobe-computer-progress-fill"
                        style={{
                          backgroundColor: workspaceReady
                            ? 'var(--accent-healthy, #1e7a56)'
                            : 'var(--accent-primary, #161616)',
                          transform: `scaleX(${Math.max(0.02, Math.min(1, progressRatio))})`,
                        }}
                      />
                    )}
                  </div>

                  <div className="sen-oobe-stage-checklist sen-oobe-computer-checklist">
                    {checklist.map((item) => (
                      <div
                        key={item.id}
                        className={`sen-oobe-stage-item sen-oobe-computer-check-item ${
                          item.done
                            ? 'is-done'
                            : item.error
                              ? 'is-error'
                              : item.paused
                                ? 'is-paused'
                                : item.active
                                  ? 'is-active'
                                  : 'is-pending'
                        }`}
                      >
                        <span>{item.label}</span>
                        <span
                          aria-hidden="true"
                          style={{
                            width: 8,
                            height: 8,
                            borderRadius: '50%',
                            flexShrink: 0,
                            backgroundColor: item.done
                              ? 'var(--accent-healthy, #1e7a56)'
                              : item.error
                                ? 'var(--accent-destructive, #dc2626)'
                                : item.paused
                                  ? 'var(--accent-warning, #b45309)'
                                  : item.active
                                    ? 'var(--accent-primary, #161616)'
                                    : 'var(--border-strong, #c4c4c4)',
                          }}
                        />
                      </div>
                    ))}
                  </div>

                  <div style={{ display: 'flex', flexDirection: 'column', gap: 6, marginTop: 8 }}>
                    <button
                      type="button"
                      className="sen-btn sen-btn--xs sen-btn--ghost"
                      style={{ alignSelf: 'flex-start' }}
                      data-testid="oobe-computer-toggle-logs"
                      onClick={() => {
                        setOobeLogsOpen((v) => !v);
                      }}
                    >
                      {oobeLogsOpen
                        ? snapshot.locale === 'ru'
                          ? `Скрыть логи установки (${snapshot.vm.consoleLines.length})`
                          : `Hide Setup Logs (${snapshot.vm.consoleLines.length})`
                        : snapshot.locale === 'ru'
                          ? `Показать логи установки (${snapshot.vm.consoleLines.length})`
                          : `Show Live Setup Logs (${snapshot.vm.consoleLines.length})`}
                    </button>
                    {oobeLogsOpen ? (
                      <div
                        className="sen-workspace-pill-logs"
                        data-testid="oobe-computer-logs"
                        style={{
                          maxHeight: 150,
                          borderRadius: 8,
                          border: '1px solid var(--border-hairline, rgba(128,128,128,0.2))',
                          backgroundColor: 'var(--surface-well, #121214)',
                        }}
                      >
                        {snapshot.vm.consoleLines.length === 0 ? (
                          <div className="sen-workspace-pill-log-line is-muted">
                            {snapshot.locale === 'ru'
                              ? 'Ожидание логов этапа…'
                              : 'Waiting for stage logs…'}
                          </div>
                        ) : (
                          snapshot.vm.consoleLines.slice(-80).map((line, idx) => (
                            <div key={`${idx}-${line.slice(0, 20)}`} className="sen-workspace-pill-log-line">
                              {line}
                            </div>
                          ))
                        )}
                      </div>
                    ) : null}
                  </div>
                </div>
              </div>
            </div>

            {effectiveError ? (
              <DownloadErrorBanner
                compact
                component={vmPhase === 'Failed' || Boolean(vmDownloadError) ? 'workspace' : 'whisper'}
                rawError={effectiveError}
                attemptCount={
                  vmPhase === 'Failed' || Boolean(vmDownloadError)
                    ? undefined
                    : whisperAddon?.failureAttempts
                }
                locale={snapshot.locale}
                testId="oobe-computer-download-error"
                retryTestId="oobe-computer-retry-btn"
                onRetry={() => {
                  void handleStartComputerSetup();
                }}
              />
            ) : null}

            <div className="sen-oobe-field-row" style={{ justifyContent: 'space-between' }}>
              <div style={{ display: 'inline-flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                {isSetupPaused ? (
                  <Button
                    variant="primary"
                    icon={<PlayIcon size={14} />}
                    disabled={isExiting}
                    data-testid={isExiting ? undefined : 'oobe-computer-resume-btn'}
                    onClick={() => void handleResumeComputerSetup()}
                  >
                    {tOpt('oobe.computer.resumeSetup', 'Resume Setup')}
                  </Button>
                ) : (
                  <Button
                    variant="primary"
                    icon={ctaIcon}
                    disabled={isSetupRunning || isExiting}
                    data-testid={isExiting ? undefined : 'oobe-computer-setup-btn'}
                    onClick={() => void handleStartComputerSetup()}
                  >
                    {ctaLabel}
                  </Button>
                )}
                {isSetupRunning ? (
                  <Button
                    variant="secondary"
                    icon={<StopSquareIcon size={14} />}
                    disabled={isExiting}
                    data-testid={isExiting ? undefined : 'oobe-computer-pause-btn'}
                    onClick={() => {
                    void handlePauseComputerSetup();
                  }}
                  >
                    {tOpt('oobe.computer.pauseSetup', 'Pause Setup')}
                  </Button>
                ) : null}
              </div>
            </div>
          </div>

          <div className="sen-oobe-footer">
            <Button
              variant="secondary"
              icon={<ChevronLeftIcon size={14} />}
              disabled={isExiting}
              onClick={() => {
                goToStep('telegram');
              }}
            >
              {tr.t('common.back')}
            </Button>
            <div className="sen-oobe-footer-actions">
              {!workspaceReady && !isSetupRunning ? (
                <Button
                  variant="ghost"
                  disabled={isExiting}
                  data-testid={isExiting ? undefined : 'oobe-skip-step-computer'}
                  onClick={() => {
                    goToStep('finish');
                  }}
                >
                  {skipStepLabel}
                </Button>
              ) : null}
              <Button
                variant={workspaceReady ? 'primary' : 'secondary'}
                icon={<ChevronRightIcon size={14} />}
                disabled={isExiting}
                onClick={() => {
                  goToStep('finish');
                }}
              >
                {isSetupRunning || isSetupPaused
                  ? tOpt('oobe.computer.continueBackground', 'Continue in background')
                  : tr.t('common.continue')}
              </Button>
            </div>
          </div>
        </>
      );
    }

    const activeProviderIcon = resolveActiveProviderIcon(snapshot.models.activeProviderId);
    const modelConfigured = Boolean(
      snapshot.models.primaryModelId || snapshot.models.activeProviderId,
    );
    const botConfigured = snapshot.botFather.tokenConfigured;
    const mtprotoConnected = snapshot.mtproto.authStep === 'connected';
    const vmPhase = snapshot.vm.phase;
    const vmDotClass =
      vmPhase === 'Ready'
        ? 'is-ready'
        : vmPhase === 'Failed'
          ? 'is-failed'
          : vmPhase === 'Provisioning' || vmPhase === 'Starting' || vmPhase === 'InstallingPlugin'
            ? 'is-busy'
            : '';

    return (
      <>
        <div className="sen-oobe-hero">
          <div className="sen-oobe-orb-stage">
            <div className="sen-oobe-aurora" aria-hidden="true" />
            <AiParticleOrb mode="idle" size={108} />
          </div>
          <h1 className="sen-oobe-title">{tr.t('oobe.finish.title')}</h1>
          <p className="sen-oobe-subtitle">{tr.t('oobe.finish.subtitle')}</p>
        </div>

        <div className="sen-oobe-summary-grid">
          <div className="sen-oobe-summary-item">
            <div className="sen-oobe-summary-head">
              <span className="sen-oobe-summary-icon" aria-hidden="true">
                {activeProviderIcon ? (
                  <ProviderIcon provider={activeProviderIcon} size={16} />
                ) : (
                  <SparkleCpuIcon size={16} />
                )}
              </span>
              <span
                className={`sen-oobe-summary-dot ${modelConfigured ? 'is-ready' : ''}`}
                aria-hidden="true"
              />
            </div>
            <span className="sen-oobe-summary-label">{tr.t('nav.screen.model')}</span>
            <span className="sen-oobe-summary-value">
              {snapshot.models.primaryModelId || tr.t('common.optional')}
            </span>
          </div>

          <div className="sen-oobe-summary-item">
            <div className="sen-oobe-summary-head">
              <span className="sen-oobe-summary-icon" aria-hidden="true">
                {botFatherExt.botAvatarDataUrl ? (
                  <img
                    src={botFatherExt.botAvatarDataUrl}
                    alt=""
                    style={{ width: '100%', height: '100%', objectFit: 'cover', borderRadius: '50%' }}
                  />
                ) : (
                  <ProviderIcon provider="telegram" size={16} />
                )}
              </span>
              <span
                className={`sen-oobe-summary-dot ${botConfigured ? 'is-ready' : ''}`}
                aria-hidden="true"
              />
            </div>
            <span className="sen-oobe-summary-label">{tr.t('oobe.telegram.botTitle')}</span>
            <span className="sen-oobe-summary-value">
              {botConfigured
                ? `@${(snapshot.botFather.botUsername ?? 'bot').replace(/^@+/, '')}`
                : tr.t('common.optional')}
            </span>
          </div>

          <div className="sen-oobe-summary-item">
            <div className="sen-oobe-summary-head">
              <span className="sen-oobe-summary-icon" aria-hidden="true">
                {mtprotoConnected && mtprotoExt.avatarDataUrl ? (
                  <img
                    src={mtprotoExt.avatarDataUrl}
                    alt=""
                    style={{ width: '100%', height: '100%', objectFit: 'cover', borderRadius: '50%' }}
                  />
                ) : mtprotoConnected ? (
                  <span style={{ fontSize: 11, fontWeight: 700, letterSpacing: '-0.02em' }}>
                    {extractInitials(mtprotoExt.displayName ?? snapshot.mtproto.accountLabel)}
                  </span>
                ) : (
                  <ProviderIcon provider="telegram" size={16} />
                )}
              </span>
              <span
                className={`sen-oobe-summary-dot ${mtprotoConnected ? 'is-ready' : ''}`}
                aria-hidden="true"
              />
            </div>
            <span className="sen-oobe-summary-label">{tr.t('oobe.telegram.personalTitle')}</span>
            <span className="sen-oobe-summary-value">
              {mtprotoConnected
                ? mtprotoExt.displayName || snapshot.mtproto.accountLabel || tr.t('common.done')
                : tr.t('common.optional')}
            </span>
          </div>

          <div className="sen-oobe-summary-item">
            <div className="sen-oobe-summary-head">
              <span className="sen-oobe-summary-icon" aria-hidden="true">
                <ComputerVmIcon size={16} />
              </span>
              <span className={`sen-oobe-summary-dot ${vmDotClass}`} aria-hidden="true" />
            </div>
            <span className="sen-oobe-summary-label">{tr.t('nav.screen.computer')}</span>
            <span className="sen-oobe-summary-value">{formatVmPhase(vmPhase)}</span>
          </div>
        </div>

        <div className="sen-oobe-footer">
          <Button
            variant="secondary"
            icon={<ChevronLeftIcon size={14} />}
            disabled={isExiting}
            onClick={() => {
              goToStep('computer');
            }}
          >
            {tr.t('common.back')}
          </Button>
          <div className="sen-oobe-footer-actions">
            <Button
              variant="primary"
              size="lg"
              icon={<CheckCircleIcon size={15} />}
              disabled={isExiting}
              data-testid={isExiting ? undefined : 'oobe-finish-btn'}
              onClick={handleComplete}
            >
              {tr.t('oobe.finish.startUsing')}
            </Button>
          </div>
        </div>
      </>
    );
  };

  return (
    <div
      className="sen-oobe-backdrop"
      dir={dir}
      lang={snapshot.locale}
      data-testid="oobe-flow"
      data-oobe-step={step}
      data-resolved-theme={resolvedTheme}
      data-reduced-motion={reducedMotion ? 'true' : 'false'}
    >
      <header className="sen-oobe-topbar">
        <nav
          ref={stepsNavRef}
          className={`sen-oobe-steps ${stepIndicator.ready ? 'has-thumb' : ''}`}
          aria-label={tr.t('app.title')}
        >
          {stepIndicator.ready ? (
            <span
              className="sen-oobe-steps-thumb"
              aria-hidden="true"
              style={{
                width: `${stepIndicator.width}px`,
                transform: `translate3d(${stepIndicator.left}px, 0, 0)`,
              }}
            />
          ) : null}
          {OOBE_STEP_ORDER.map((s) => (
            <button
              key={s}
              ref={(el) => {
                stepPillRefs.current[s] = el;
              }}
              type="button"
              className={`sen-oobe-step-pill ${step === s ? 'is-active' : ''}`}
              onClick={() => {
                goToStep(s);
              }}
            >
              <span className="sen-oobe-step-dot" aria-hidden="true" />
              <span>
                {s === 'computer'
                  ? tOpt('oobe.step.computer', tr.t('nav.screen.computer'))
                  : tr.t(`oobe.step.${s}`)}
              </span>
            </button>
          ))}
        </nav>

        <div className="sen-oobe-topbar-controls">
          <SelectMenu
            ariaLabel={tr.t('controls.locale.label')}
            options={localeOptions}
            value={snapshot.locale}
            data-testid="oobe-locale-select"
            onChange={(loc) => {
              void runAction((b) => b.setLocale(loc)).catch(() => undefined);
            }}
          />
          <div
            ref={themeWrapRef}
            className="sen-oobe-theme-wrap"
            onPointerDownCapture={captureThemePointerOrigin}
            onClickCapture={captureThemePointerOrigin}
          >
            <SegmentedControl
              ariaLabel={tr.t('controls.theme.label')}
              value={activeThemeMode}
              data-testid="oobe-theme-toggle"
              options={[
                { value: 'light', label: tr.t('controls.theme.light') },
                { value: 'dark', label: tr.t('controls.theme.dark') },
                { value: 'system', label: tr.t('controls.theme.system') },
              ]}
              onChange={handleThemeSelect}
            />
          </div>
          <button
            type="button"
            className="sen-oobe-skip-btn"
            data-testid="oobe-skip-btn"
            onClick={handleSkip}
          >
            {skipButtonLabel}
          </button>
        </div>
      </header>

      <main className="sen-oobe-main">
        <div className="sen-oobe-stages-wrap" data-transition-dir={direction}>
          {exitingStep !== null ? (
            <section
              key={`exit-${exitingStep}-${transitionSeq}`}
              className={`sen-oobe-stage sen-oobe-stage--exiting is-dir-${direction}`}
              aria-hidden="true"
              data-direction={direction}
            >
              {renderStageContent(exitingStep, true)}
            </section>
          ) : null}

          <section
            key={`enter-${step}-${transitionSeq}`}
            className={`sen-oobe-stage ${
              transitionSeq > 0 && !reducedMotion
                ? `sen-oobe-stage--entering is-dir-${direction}`
                : ''
            }`}
            data-testid={`oobe-stage-${step}`}
            data-direction={direction}
          >
            {renderStageContent(step, false)}
          </section>
        </div>
      </main>
    </div>
  );
}
