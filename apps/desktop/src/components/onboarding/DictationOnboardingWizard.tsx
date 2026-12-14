import { useCallback, useEffect, useId, useMemo, useRef, useState } from 'react';
import { createTranslator, getDirection, isRtlLocale, type Translator } from '@dictator-liberated/i18n';
import { useMotion } from '../../theme';
import { FloatingDictationHud } from '../hud';
import type { HudPhase } from '../hud';
import {
  CheckCircleIcon,
  ChevronLeftIcon,
  ChevronRightIcon,
  CopyIcon,
  DownloadErrorBanner,
  EyeIcon,
  LinkIcon,
  MicIcon,
  PlayIcon,
  UpdatesDownloadIcon,
} from '../ui';
import { LiveWaveformVisualizer } from '../ui/LiveWaveformVisualizer';
import { PermissionGuideOverlay } from './PermissionGuideOverlay';
import { ShortcutRecorder } from './ShortcutRecorder';
import {
  AccessibilityKeyIcon,
  CheckIcon,
  ChevronDownIcon,
  CpuChipIcon,
  ExternalLinkIcon,
  GlobeSpeechIcon,
  RefreshIcon,
  ShieldAlertIcon,
  ShieldCheckIcon,
  WaveformPipelineIllustration,
} from './icons';
import type {
  DictationOnboardingWizardProps,
  LanguageOption,
  OnboardingStep,
  PermissionStatus,
  PermissionTarget,
  PracticeHintKind,
  ShortcutBinding,
  ShortcutMode,
  SpeechEngineId,
} from './types';
import './onboarding.css';

const STEP_SEQUENCE_5: readonly OnboardingStep[] = ['step1', 'step2', 'step3', 'step4', 'step5'];
const STEP_SEQUENCE_4: readonly OnboardingStep[] = ['step1', 'step2', 'step3', 'step4'];

function getSpeechEngines(tr: Translator): readonly {
  readonly id: SpeechEngineId;
  readonly name: string;
  readonly badge: string;
  readonly detail: string;
}[] {
  const isRu = tr.locale === 'ru';
  return [
    {
      id: 'vm-whisper',
      name: tr.t('dictation.speech.engineWhisper'),
      badge: isRu ? 'Высокая точность' : 'High accuracy',
      detail: isRu
        ? 'Приватное мультиязычное распознавание речи внутри виртуального компьютера.'
        : 'Private multilingual speech recognition inside your virtual computer.',
    },
    {
      id: 'auto',
      name: tr.t('dictation.speech.engineAuto'),
      badge: isRu ? 'Авто' : 'Automatic',
      detail: isRu
        ? 'Автоматически выбирает лучший доступный локальный движок распознавания.'
        : 'Picks the best available local recognition engine automatically.',
    },
  ];
}

function getLanguageOptions(tr: Translator): readonly LanguageOption[] {
  return [
    {
      code: 'auto',
      label: tr.t('dictation.speech.languageAuto'),
      detail: tr.locale === 'ru' ? 'Определяет язык автоматически' : 'Detects your active language',
    },
    { code: 'en-US', label: 'English (US)', detail: 'en-US' },
    { code: 'ru-RU', label: 'Русский (RU)', detail: 'ru-RU' },
    { code: 'uk-UA', label: 'Українська (UK)', detail: 'uk-UA' },
    { code: 'es-ES', label: 'Español (ES)', detail: 'es-ES' },
    { code: 'it-IT', label: 'Italiano (IT)', detail: 'it-IT' },
    { code: 'fa-IR', label: 'فارسی (FA)', detail: 'fa-IR · RTL' },
  ];
}

const DEFAULT_SHORTCUT: ShortcutBinding = {
  key: 'Alt',
  modifiers: [],
  side: 'Right',
  isModifierOnly: true,
};

function statusLabel(status: PermissionStatus, tr: Translator): string {
  switch (status) {
    case 'granted':
      return tr.t('common.granted');
    case 'denied':
      return tr.t('common.missing');
    case 'stale':
      return tr.t('dictation.wizard.permissionRepair');
    case 'optional':
      return tr.t('common.optional');
    case 'pending':
      return tr.t('common.pending');
  }
}

function formatShortcutDisplay(binding: ShortcutBinding): string {
  if (binding.isModifierOnly) {
    return binding.side === 'Either' ? binding.key : `${binding.side} ${binding.key}`;
  }
  return [...binding.modifiers, binding.key].join(' + ');
}

function matchesShortcutEvent(event: KeyboardEvent, binding: ShortcutBinding): boolean {
  const key = event.key;
  if (binding.isModifierOnly) {
    const targetMod = binding.key.toLowerCase();
    const pressedMod =
      key === 'Alt' || key === 'AltGraph'
        ? 'alt'
        : key === 'Control'
          ? 'ctrl'
          : key === 'Shift'
            ? 'shift'
            : key === 'Meta' || key === 'OS'
              ? 'super'
              : '';
    if (!pressedMod || pressedMod !== targetMod) {
      return false;
    }
    if (binding.side === 'Left') return event.location === 1;
    if (binding.side === 'Right') return event.location === 2;
    return true;
  }

  const normalizedKey =
    key === ' ' ? 'Space' : key.length === 1 ? key.toUpperCase() : key;
  if (normalizedKey.toLowerCase() !== binding.key.toLowerCase()) {
    return false;
  }
  const mods = new Set(binding.modifiers.map((m) => m.toLowerCase()));
  return (
    event.ctrlKey === (mods.has('ctrl') || mods.has('control')) &&
    event.altKey === (mods.has('alt') || mods.has('option')) &&
    event.shiftKey === mods.has('shift') &&
    event.metaKey === (mods.has('super') || mods.has('meta'))
  );
}

export function DictationOnboardingWizard({
  step: controlledStep,
  defaultStep = 'step1',
  onStepChange,
  locale = 'en',
  microphoneStatus: controlledMic = 'pending',
  accessibilityStatus: controlledAcc = 'pending',
  speechPermissionStatus = 'optional',
  showPermissionGuide: controlledGuide,
  permissionGuideTimeoutSeconds = 12,
  selectedEngine: controlledEngine,
  selectedLanguage: controlledLanguage,
  modelDownloadProgress = null,
  whisperInstalled: controlledWhisperInstalled = false,
  whisperError = null,
  whisperFailureAttempts = 0,
  whisperInstalling = false,
  onRetryWhisper,
  vmReady = false,
  vmPhase = 'Stopped',
  shortcut: controlledShortcut,
  shortcutMode: controlledMode,
  cancelKey: controlledCancelKey,
  practiceHint: controlledHint,
  practiceTranscript: controlledTranscript,
  audioDevices = [],
  selectedInputDeviceId = 'auto-builtin',
  liveRecording = false,
  liveRmsLevel = 0,
  livePeakLevel = 0,
  liveStatusMessage = null,
  micTestActive = true,
  shortcutStatus = null,
  interactiveFlow = false,
  autoAdvanceOnPermissions = true,
  inModal = false,
  onSelectInputDevice,
  onRefreshAudioDevices,
  onStartLiveMic,
  onStopLiveMic,
  subscribeMicLevel,
  onBindShortcut,
  onCopyManualSnippet,
  onStartVmAndWhisper,
  onGrantMicrophone,
  onGrantAccessibility,
  onOpenOsSettings,
  onRepairStalePermission,
  onSelectEngine,
  onSelectLanguage,
  onInstallWhisper,
  onShortcutChange,
  onShortcutModeChange,
  onCancelKeyChange,
  onPracticeTrigger,
  onDismiss,
  onFinish,
}: DictationOnboardingWizardProps & { readonly inModal?: boolean }) {
  const { reducedMotion } = useMotion();
  const tr = useMemo(() => createTranslator(locale), [locale]);
  const isRu = tr.locale === 'ru';
  const speechEngines = useMemo(() => getSpeechEngines(tr), [tr]);
  const languageOptions = useMemo(() => getLanguageOptions(tr), [tr]);
  const titleId = useId();
  const listboxId = useId();
  const micListboxId = useId();

  const [uncontrolledStep, setUncontrolledStep] = useState<OnboardingStep>(defaultStep);
  const currentStep = controlledStep ?? uncontrolledStep;

  const [micState, setMicState] = useState<PermissionStatus>(controlledMic);
  const [accState, setAccState] = useState<PermissionStatus>(controlledAcc);
  useEffect(() => {
    setMicState(controlledMic);
  }, [controlledMic]);
  useEffect(() => {
    setAccState(controlledAcc);
  }, [controlledAcc]);

  const [guideOpen, setGuideOpen] = useState<boolean>(
    controlledGuide ?? (controlledMic !== 'granted' || (controlledAcc !== 'granted' && controlledAcc !== 'optional')),
  );
  const [guideTarget, setGuideTarget] = useState<PermissionTarget>(
    controlledMic !== 'granted' ? 'microphone' : 'accessibility',
  );
  useEffect(() => {
    if (controlledGuide !== undefined) {
      setGuideOpen(controlledGuide);
    }
  }, [controlledGuide]);

  const [engineState, setEngineState] = useState<SpeechEngineId>(controlledEngine ?? 'vm-whisper');
  const activeEngine = controlledEngine ?? engineState;

  const [languageState, setLanguageState] = useState<string>(controlledLanguage ?? 'auto');
  const activeLanguage = controlledLanguage ?? languageState;
  const [langMenuOpen, setLangMenuOpen] = useState(false);
  const [langActiveIdx, setLangActiveIdx] = useState(() =>
    Math.max(
      0,
      languageOptions.findIndex((item) => item.code === (controlledLanguage ?? 'auto')),
    ),
  );
  const langComboRef = useRef<HTMLDivElement | null>(null);

  const [micMenuOpen, setMicMenuOpen] = useState(false);
  const micComboRef = useRef<HTMLDivElement | null>(null);
  const [micAudioDetected, setMicAudioDetected] = useState(false);

  const [whisperState, setWhisperState] = useState(controlledWhisperInstalled);
  useEffect(() => {
    setWhisperState(controlledWhisperInstalled);
  }, [controlledWhisperInstalled]);

  const [shortcutState, setShortcutState] = useState<ShortcutBinding>(
    controlledShortcut ?? DEFAULT_SHORTCUT,
  );
  const activeShortcut = controlledShortcut ?? shortcutState;

  const [modeState, setModeState] = useState<ShortcutMode>(controlledMode ?? 'HoldOrDoubleTap');
  const activeMode = controlledMode ?? modeState;

  const [cancelKeyState, setCancelKeyState] = useState<string>(controlledCancelKey ?? 'Escape');
  const activeCancelKey = controlledCancelKey ?? cancelKeyState;

  const [keyTestedOk, setKeyTestedOk] = useState(false);

  const [practiceHintState, setPracticeHintState] = useState<PracticeHintKind>(
    controlledHint ?? 'idle',
  );
  const activeHint = controlledHint ?? practiceHintState;

  const [practiceText, setPracticeText] = useState<string>(
    controlledTranscript ?? '',
  );
  useEffect(() => {
    if (controlledTranscript !== undefined) {
      setPracticeText(controlledTranscript);
    }
  }, [controlledTranscript]);

  const [practiceHudPhase, setPracticeHudPhase] = useState<HudPhase>('listening');
  const [repairAttempted, setRepairAttempted] = useState(false);
  const [repairError, setRepairError] = useState<string | null>(null);
  const [autoAdvancing, setAutoAdvancing] = useState(false);
  const practiceInputRef = useRef<HTMLTextAreaElement | null>(null);

  const direction = getDirection(locale);
  const isRtl = isRtlLocale(locale);

  const stepSeq = interactiveFlow ? STEP_SEQUENCE_4 : STEP_SEQUENCE_5;
  const [stepDir, setStepDir] = useState<'forward' | 'back'>('forward');
  const prevStepRef = useRef<OnboardingStep>(currentStep);

  useEffect(() => {
    const prev = prevStepRef.current;
    if (prev !== currentStep) {
      const prevIdx = stepSeq.indexOf(prev);
      const nextIdx = stepSeq.indexOf(currentStep);
      if (prevIdx !== -1 && nextIdx !== -1) {
        setStepDir(nextIdx < prevIdx ? 'back' : 'forward');
      } else {
        setStepDir('forward');
      }
      setRepairAttempted(false);
      setRepairError(null);
      prevStepRef.current = currentStep;
    }
  }, [currentStep, stepSeq]);

  const goToStep = useCallback(
    (next: OnboardingStep) => {
      const curIdx = stepSeq.indexOf(currentStep);
      const nextIdx = stepSeq.indexOf(next);
      if (curIdx !== -1 && nextIdx !== -1) {
        setStepDir(nextIdx < curIdx ? 'back' : 'forward');
      } else {
        setStepDir('forward');
      }
      if (controlledStep === undefined) {
        setUncontrolledStep(next);
      }
      onStepChange?.(next);
    },
    [controlledStep, currentStep, onStepChange, stepSeq],
  );

  // Step 2: 0.7s auto-advance when permissions transition to granted (preserved for standalone/test flows)
  useEffect(() => {
    if (!autoAdvanceOnPermissions || currentStep !== 'step2') {
      setAutoAdvancing(false);
      return undefined;
    }

    if (micState === 'granted' && accState === 'granted') {
      setAutoAdvancing(true);
      const timer = window.setTimeout(() => {
        setAutoAdvancing(false);
        goToStep('step3');
      }, 700);
      return () => {
        window.clearTimeout(timer);
      };
    }

    setAutoAdvancing(false);
    return undefined;
  }, [autoAdvanceOnPermissions, currentStep, micState, accState, goToStep]);

  // Step 2: Interactive live key verification
  useEffect(() => {
    if (currentStep !== 'step2') {
      return undefined;
    }
    const handleKeyDown = (event: KeyboardEvent) => {
      if (matchesShortcutEvent(event, activeShortcut)) {
        setKeyTestedOk(true);
      }
    };
    window.addEventListener('keydown', handleKeyDown, true);
    return () => {
      window.removeEventListener('keydown', handleKeyDown, true);
    };
  }, [currentStep, activeShortcut]);

  // Step 4: Auto-focus sample textarea when entering Practice step
  useEffect(() => {
    if (currentStep === 'step4') {
      practiceInputRef.current?.focus();
    }
  }, [currentStep]);

  useEffect(() => {
    if (liveRecording) {
      setPracticeHudPhase('listening');
    }
  }, [liveRecording]);

  // Close custom language / mic listboxes on outside click
  useEffect(() => {
    if (!langMenuOpen && !micMenuOpen) {
      return undefined;
    }
    const onPointerDown = (event: MouseEvent) => {
      if (langMenuOpen && langComboRef.current && !langComboRef.current.contains(event.target as Node)) {
        setLangMenuOpen(false);
      }
      if (micMenuOpen && micComboRef.current && !micComboRef.current.contains(event.target as Node)) {
        setMicMenuOpen(false);
      }
    };
    document.addEventListener('mousedown', onPointerDown);
    return () => {
      document.removeEventListener('mousedown', onPointerDown);
    };
  }, [langMenuOpen, micMenuOpen]);

  const selectedLanguageOption = useMemo(
    () =>
      languageOptions.find((item) => item.code === activeLanguage) ??
      languageOptions[0] ?? { code: 'auto', label: tr.t('dictation.speech.languageAuto'), detail: '' },
    [activeLanguage, languageOptions, tr],
  );

  const micOptions = useMemo(() => {
    if (audioDevices.length > 0) {
      return audioDevices;
    }
    return [
      {
        uid: 'auto-builtin',
        name: tr.t('dictation.systemDefaultMic'),
        transport: tr.t('dictation.defaultBadge'),
        isDefault: true,
      },
    ];
  }, [audioDevices, tr]);

  const selectedMicOption = useMemo(
    () =>
      micOptions.find((d) => d.uid === selectedInputDeviceId) ??
      micOptions[0] ?? {
        uid: 'auto-builtin',
        name: tr.t('dictation.systemDefaultMic'),
        transport: tr.t('dictation.defaultBadge'),
        isDefault: true,
      },
    [micOptions, selectedInputDeviceId, tr],
  );

  const handleSelectLanguage = useCallback(
    (code: string) => {
      if (controlledLanguage === undefined) {
        setLanguageState(code);
      }
      onSelectLanguage?.(code);
      setLangMenuOpen(false);
    },
    [controlledLanguage, onSelectLanguage],
  );

  const handleLanguageKeyDown = (event: React.KeyboardEvent<HTMLButtonElement>) => {
    if (!langMenuOpen) {
      if (event.key === 'ArrowDown' || event.key === 'ArrowUp' || event.key === 'Enter' || event.key === ' ') {
        event.preventDefault();
        setLangMenuOpen(true);
      }
      return;
    }

    if (event.key === 'Escape') {
      event.preventDefault();
      setLangMenuOpen(false);
      return;
    }

    if (event.key === 'ArrowDown') {
      event.preventDefault();
      setLangActiveIdx((prev) => (prev + 1) % languageOptions.length);
      return;
    }

    if (event.key === 'ArrowUp') {
      event.preventDefault();
      setLangActiveIdx((prev) => (prev - 1 + languageOptions.length) % languageOptions.length);
      return;
    }

    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      const chosen = languageOptions[langActiveIdx];
      if (chosen) {
        handleSelectLanguage(chosen.code);
      }
    }
  };

  const handlePracticeSimulate = () => {
    onPracticeTrigger?.();
    if (controlledHint === undefined) {
      setPracticeHintState('success');
    }
    setPracticeHudPhase('transcribing');
    if (controlledTranscript === undefined) {
      setPracticeText('Hello, this is a live dictation test.');
    }
  };

  const stepIndex = stepSeq.indexOf(currentStep);
  const stepBadge =
    currentStep === 'revoked-mid-use'
      ? tr.t('onboarding.revoked.badge')
      : tr.t('onboarding.stepBadge', { current: Math.max(1, stepIndex + 1), total: stepSeq.length });

  const bothRequiredGranted =
    micState === 'granted' && (accState === 'granted' || accState === 'optional');

  const canTranscribe = vmReady && whisperState;

  const manualSnippet = shortcutStatus?.manualSnippet?.trim() || '';

  const shortcutStatusLabel =
    shortcutStatus?.backend === 'system' && shortcutStatus.active
      ? tr.t('desktopSettings.shortcut.activeStatus')
      : shortcutStatus?.backend === 'portal' && shortcutStatus.active
        ? tr.t('dictation.guide.step2PortalActive')
        : tr.t('desktopSettings.shortcut.inAppStatus');

  return (
    <section
      className={`sen-ob-stage ${currentStep === 'step2' ? 'is-wide' : ''} ${inModal ? 'is-modal' : ''}`.trim()}
      data-layer="Screen_DictationOnboarding"
      data-testid="dictation-onboarding-wizard"
      data-state={currentStep}
      data-reduced-motion={reducedMotion ? 'true' : 'false'}
      dir={direction}
      lang={locale}
    >
      <div
        className={`sen-ob-layout ${currentStep === 'step2' && guideOpen ? 'has-guide' : ''}`}
      >
        <div
          className="sen-ob-sheet motion-panel"
          role="dialog"
          aria-modal="true"
          aria-labelledby={titleId}
          data-layer={`OnboardingWizard_${currentStep}`}
        >
          <header className="sen-ob-header">
            <div className="sen-ob-badges">
              <span className="sen-ob-pill sen-ob-pill--accent" data-testid="onboarding-step-badge">
                {stepBadge}
              </span>
              {currentStep === 'step2' && autoAdvanceOnPermissions ? (
                <span
                  className={`sen-ob-pill ${autoAdvancing ? 'sen-ob-pill--healthy' : ''}`}
                  data-testid="onboarding-autoadvance-pill"
                >
                  {autoAdvancing
                    ? isRu
                      ? 'Переход через 0.7с…'
                      : 'Advancing in 0.7s…'
                    : tr.t('onboarding.step2.autoAdvance')}
                </span>
              ) : null}
              {currentStep === 'revoked-mid-use' ? (
                <span className="sen-ob-pill sen-ob-pill--danger">{tr.t('dictation.wizard.permissionRepair')}</span>
              ) : null}
            </div>

            {currentStep === 'step1' && (
              <>
                <h2 id={titleId} className="sen-ob-title">
                  {tr.t('dictation.guide.step1Title')}
                </h2>
                <p className="sen-ob-subtitle">
                  {tr.t('onboarding.step1.desc')}
                </p>
              </>
            )}

            {currentStep === 'step2' && (
              <>
                <h2 id={titleId} className="sen-ob-title">
                  {tr.t('dictation.guide.step2Title')}
                </h2>
                <p className="sen-ob-subtitle">
                  {tr.t('dictation.guide.step2Prompt')}
                </p>
              </>
            )}

            {currentStep === 'step3' && (
              <>
                <h2 id={titleId} className="sen-ob-title">
                  {tr.t('dictation.guide.step3Title')}
                </h2>
                <p className="sen-ob-subtitle">
                  {tr.t('onboarding.step3.primaryLanguageDesc')}
                </p>
              </>
            )}

            {currentStep === 'step4' && (
              <>
                <h2 id={titleId} className="sen-ob-title">
                  {tr.t('dictation.guide.step4Title')}
                </h2>
                <p className="sen-ob-subtitle">
                  {tr.t('onboarding.step4.instruction', {
                    shortcut: formatShortcutDisplay(activeShortcut),
                  })}
                </p>
              </>
            )}

            {currentStep === 'step5' && (
              <>
                <h2 id={titleId} className="sen-ob-title">
                  {tr.t('onboarding.step5.title')}
                </h2>
                <p className="sen-ob-subtitle">
                  {tr.t('onboarding.step5.desc')}
                </p>
              </>
            )}

            {currentStep === 'revoked-mid-use' && (
              <>
                <h2 id={titleId} className="sen-ob-title">
                  {tr.t('onboarding.revoked.title')}
                </h2>
                <p className="sen-ob-subtitle">
                  {tr.t('onboarding.revoked.desc')}
                </p>
              </>
            )}
          </header>

          <div className="sen-ob-body">
            <div key={currentStep} className={`sen-ob-step-pane is-${stepDir}`}>
            {currentStep === 'step1' && (
              <div className="sen-ob-intro-panel" data-testid="onboarding-step-1">
                <div className="sen-ob-row sen-ob-row--dropdown">
                  <div className="sen-ob-row-icon">
                    <MicIcon size={17} />
                  </div>
                  <div className="sen-ob-row-main">
                    <div className="sen-ob-row-title">{tr.t('dictation.permissions.micTitle')}</div>
                    <div className="sen-ob-row-desc">
                      {selectedMicOption.transport}
                    </div>
                  </div>
                  <div className="sen-ob-row-action">
                    <div ref={micComboRef} className="sen-combobox">
                      <button
                        type="button"
                        role="combobox"
                        aria-expanded={micMenuOpen}
                        aria-haspopup="listbox"
                        aria-controls={micListboxId}
                        aria-label="Microphone device"
                        data-testid="onboarding-mic-picker-trigger"
                        className="sen-combobox-trigger motion-snappy"
                        onClick={() => {
                          setMicMenuOpen((prev) => !prev);
                        }}
                      >
                        <span className="sen-combobox-value">{selectedMicOption.name}</span>
                        <ChevronDownIcon size={15} />
                      </button>
                      {micMenuOpen ? (
                        <ul
                          id={micListboxId}
                          role="listbox"
                          aria-label="Microphone options"
                          className="sen-combobox-menu motion-panel"
                        >
                          {micOptions.map((dev) => {
                            const isSelected = dev.uid === selectedMicOption.uid;
                            return (
                              <li
                                key={dev.uid}
                                role="option"
                                aria-selected={isSelected}
                                className={`sen-combobox-option ${isSelected ? 'is-selected' : ''}`}
                                onClick={() => {
                                  onSelectInputDevice?.(dev.uid);
                                  setMicMenuOpen(false);
                                }}
                              >
                                <div className="sen-combobox-option-text">
                                  <span className="sen-combobox-option-label">{dev.name}</span>
                                  <span className="sen-combobox-option-detail">
                                    {dev.transport}
                                    {dev.isDefault ? ` · ${tr.t('dictation.defaultBadge')}` : ''}
                                  </span>
                                </div>
                                {isSelected ? <CheckIcon size={15} /> : null}
                              </li>
                            );
                          })}
                        </ul>
                      ) : null}
                    </div>
                    {onRefreshAudioDevices ? (
                      <button
                        type="button"
                        className="sen-ob-btn sen-ob-btn--secondary sen-ob-btn--sm motion-snappy"
                        aria-label="Refresh microphones"
                        onClick={onRefreshAudioDevices}
                      >
                        <RefreshIcon size={14} />
                      </button>
                    ) : null}
                  </div>
                </div>

                <LiveWaveformVisualizer
                  active={micTestActive}
                  subscribeMicLevel={subscribeMicLevel}
                  onSpeechDetected={() => {
                    setMicAudioDetected(true);
                  }}
                  quietLabel={tr.t('dictation.listeningPrompt')}
                  speakingLabel={tr.t('dictation.voiceDetected')}
                  idleLabel={tr.t('dictation.micReady')}
                  data-testid="onboarding-step1-waveform"
                />

                <div
                  className={`sen-ob-mic-detected ${micAudioDetected ? 'is-heard' : ''}`}
                  data-testid="onboarding-mic-heard"
                >
                  <span>
                    {micAudioDetected
                      ? tr.t('dictation.guide.step1Detected')
                      : tr.t('dictation.listeningPrompt')}
                  </span>
                  {micAudioDetected ? <CheckIcon size={16} /> : <MicIcon size={15} />}
                </div>

                <div className="sen-ob-illustration-card">
                  <WaveformPipelineIllustration />
                  <div className="sen-ob-pipeline-labels">
                    <span>{tr.t('dictation.globalShortcut')}</span>
                    <span>{tr.t('dictation.permissions.micTitle')}</span>
                    <span>{tr.t('hud.preview.inserted')}</span>
                  </div>
                </div>
                <div className="sen-ob-feature-grid">
                  <div className="sen-ob-feature-item">
                    <ShieldCheckIcon size={16} />
                    <span>{tr.t('hud.preview.passwordProtected')}</span>
                  </div>
                  <div className="sen-ob-feature-item">
                    <CpuChipIcon size={16} />
                    <span>{tr.t('dictation.speech.engineWhisper')}</span>
                  </div>
                </div>
              </div>
            )}

            {currentStep === 'step2' && (
              <div className="sen-ob-list" data-testid="onboarding-step-2">
                <ShortcutRecorder
                  value={activeShortcut}
                  mode={activeMode}
                  cancelKey={activeCancelKey}
                  locale={locale}
                  compact
                  onChange={(binding) => {
                    setKeyTestedOk(false);
                    if (controlledShortcut === undefined) {
                      setShortcutState(binding);
                    }
                    onShortcutChange?.(binding);
                  }}
                  onModeChange={(nextMode) => {
                    if (controlledMode === undefined) {
                      setModeState(nextMode);
                    }
                    onShortcutModeChange?.(nextMode);
                  }}
                  onCancelKeyChange={(nextKey) => {
                    if (controlledCancelKey === undefined) {
                      setCancelKeyState(nextKey);
                    }
                    onCancelKeyChange?.(nextKey);
                  }}
                />

                <div
                  className={`sen-ob-keytest-banner ${keyTestedOk ? 'is-verified' : ''}`}
                  data-testid="onboarding-key-tested"
                >
                  <span>
                    {keyTestedOk ? (
                      <>
                        {isRu ? 'Клавиша ' : 'Talk key '}
                        <bdi dir="ltr" className="sen-kbd">
                          {formatShortcutDisplay(activeShortcut)}
                        </bdi>
                        {isRu ? ' подтверждена!' : ' verified!'}
                      </>
                    ) : (
                      <>
                        {isRu ? 'Нажмите ' : 'Press '}
                        <bdi dir="ltr" className="sen-kbd">
                          {formatShortcutDisplay(activeShortcut)}
                        </bdi>
                        {isRu ? ' прямо сейчас для проверки' : ' right now to test it'}
                      </>
                    )}
                  </span>
                  {keyTestedOk ? <CheckIcon size={16} /> : null}
                </div>

                <div className="sen-ob-hypr-box">
                  <div className="sen-ob-practice-head">
                    <span>{tr.t('dictation.globalShortcut')}</span>
                    <span
                      className={`sen-ob-pill ${shortcutStatus?.active ? 'sen-ob-pill--healthy' : ''}`}
                      data-testid="onboarding-shortcut-status-badge"
                    >
                      {shortcutStatusLabel}
                    </span>
                  </div>
                  <div className="sen-ob-hypr-snippet">
                    {manualSnippet ? <bdi dir="ltr">{manualSnippet}</bdi> : null}
                    <div style={{ display: 'inline-flex', gap: 6, flexShrink: 0 }}>
                      {manualSnippet && onCopyManualSnippet ? (
                        <button
                          type="button"
                          className="sen-ob-btn sen-ob-btn--secondary sen-ob-btn--sm motion-snappy"
                          onClick={() => {
                            onCopyManualSnippet(manualSnippet);
                          }}
                        >
                          <CopyIcon size={14} />
                          <span>{tr.t('common.copy')}</span>
                        </button>
                      ) : null}
                      {onBindShortcut ? (
                        <button
                          type="button"
                          className="sen-ob-btn sen-ob-btn--primary sen-ob-btn--sm motion-snappy"
                          data-testid="onboarding-bind-shortcut-btn"
                          onClick={onBindShortcut}
                        >
                          <LinkIcon size={14} />
                          <span>{tr.t('dictation.registerShortcut')}</span>
                        </button>
                      ) : null}
                    </div>
                  </div>
                </div>

                <div className="sen-ob-row">
                  <div className="sen-ob-row-icon">
                    <MicIcon size={17} />
                  </div>
                  <div className="sen-ob-row-main">
                    <div className="sen-ob-row-title">{tr.t('dictation.permissions.micTitle')}</div>
                    <div className="sen-ob-row-desc">
                      {tr.t('dictation.permissions.micDesc')}
                    </div>
                  </div>
                  <div className="sen-ob-row-action">
                    <span
                      className={`sen-ob-status-chip is-${micState}`}
                      data-testid="perm-status-microphone"
                    >
                      {statusLabel(micState, tr)}
                    </span>
                    {micState !== 'granted' ? (
                      <button
                        type="button"
                        className="sen-ob-btn sen-ob-btn--primary sen-ob-btn--sm motion-snappy"
                        data-testid="grant-microphone-btn"
                        onClick={() => {
                          setGuideTarget('microphone');
                          setGuideOpen(true);
                          if (onGrantMicrophone) {
                            onGrantMicrophone();
                          } else {
                            setMicState('granted');
                          }
                        }}
                      >
                        <CheckIcon size={14} />
                        <span>{tr.t('common.grant')}</span>
                      </button>
                    ) : null}
                  </div>
                </div>

                <div className="sen-ob-row">
                  <div className="sen-ob-row-icon">
                    <AccessibilityKeyIcon size={17} />
                  </div>
                  <div className="sen-ob-row-main">
                    <div className="sen-ob-row-title">{tr.t('dictation.permissions.accessibilityTitle')}</div>
                    <div className="sen-ob-row-desc">
                      {tr.t('dictation.permissions.accessibilityDesc')}
                    </div>
                  </div>
                  <div className="sen-ob-row-action">
                    <span
                      className={`sen-ob-status-chip is-${accState}`}
                      data-testid="perm-status-accessibility"
                    >
                      {statusLabel(accState, tr)}
                    </span>
                    {accState !== 'granted' && accState !== 'optional' ? (
                      <button
                        type="button"
                        className="sen-ob-btn sen-ob-btn--primary sen-ob-btn--sm motion-snappy"
                        data-testid="grant-accessibility-btn"
                        onClick={() => {
                          setGuideTarget('accessibility');
                          setGuideOpen(true);
                          if (onGrantAccessibility) {
                            onGrantAccessibility();
                          } else {
                            setAccState('granted');
                          }
                        }}
                      >
                        <span>{tr.t('dictation.wizard.grantOsSettings')}</span>
                        <ExternalLinkIcon size={14} />
                      </button>
                    ) : null}
                  </div>
                </div>

                {speechPermissionStatus !== 'optional' ? (
                  <div className="sen-ob-row">
                    <div className="sen-ob-row-icon">
                      <GlobeSpeechIcon size={17} />
                    </div>
                    <div className="sen-ob-row-main">
                      <div className="sen-ob-row-title">{tr.t('dictation.permissions.speechTitle')}</div>
                      <div className="sen-ob-row-desc">
                        {tr.t('dictation.permissions.speechDesc')}
                      </div>
                    </div>
                    <div className="sen-ob-row-action">
                      <span className={`sen-ob-status-chip is-${speechPermissionStatus}`}>
                        {statusLabel(speechPermissionStatus, tr)}
                      </span>
                    </div>
                  </div>
                ) : null}
              </div>
            )}

            {currentStep === 'step3' && (
              <div className="sen-ob-stack" data-testid="onboarding-step-3">
                <div className="sen-ob-field-group">
                  <span className="sen-ob-section-label">{tr.t('dictation.speech.engine')}</span>
                  <div
                    className="sen-engine-grid"
                    role="radiogroup"
                    aria-label={tr.t('dictation.speech.engine')}
                    data-testid="speech-engine-selector"
                  >
                    {speechEngines.map((engine) => {
                      const selected = activeEngine === engine.id;
                      const labelId = `${titleId}-engine-${engine.id}-label`;
                      const descId = `${titleId}-engine-${engine.id}-desc`;
                      return (
                        <button
                          key={engine.id}
                          type="button"
                          role="radio"
                          aria-checked={selected}
                          aria-labelledby={labelId}
                          aria-describedby={descId}
                          data-engine={engine.id}
                          className={`sen-engine-card motion-snappy ${selected ? 'is-selected' : ''}`}
                          onClick={() => {
                            if (controlledEngine === undefined) {
                              setEngineState(engine.id);
                            }
                            onSelectEngine?.(engine.id);
                          }}
                        >
                          <div className="sen-engine-card-top">
                            <span id={labelId} className="sen-engine-name">
                              {engine.name}
                            </span>
                            <span className="sen-ob-pill">{engine.badge}</span>
                          </div>
                          <span id={descId} className="sen-engine-desc">
                            {engine.detail}
                          </span>
                        </button>
                      );
                    })}
                  </div>
                </div>

                <div className="sen-ob-row sen-ob-row--dropdown">
                  <div className="sen-ob-row-main">
                    <div className="sen-ob-row-title">{tr.t('dictation.primaryLanguage')}</div>
                    <div className="sen-ob-row-desc">
                      {tr.t('onboarding.step3.primaryLanguageDesc')}
                    </div>
                  </div>

                  <div ref={langComboRef} className="sen-combobox">
                    <button
                      type="button"
                      role="combobox"
                      aria-expanded={langMenuOpen}
                      aria-haspopup="listbox"
                      aria-controls={listboxId}
                      aria-label={tr.t('dictation.primaryLanguage')}
                      data-testid="language-picker-trigger"
                      className="sen-combobox-trigger motion-snappy"
                      onClick={() => {
                        setLangMenuOpen((prev) => !prev);
                      }}
                      onKeyDown={handleLanguageKeyDown}
                    >
                      <span className="sen-combobox-value">{selectedLanguageOption.label}</span>
                      <ChevronDownIcon size={15} />
                    </button>

                    {langMenuOpen ? (
                      <ul
                        id={listboxId}
                        role="listbox"
                        aria-label={tr.t('dictation.primaryLanguage')}
                        data-testid="language-picker-listbox"
                        className="sen-combobox-menu motion-panel"
                      >
                        {languageOptions.map((option, idx) => {
                          const isSelected = option.code === activeLanguage;
                          const isHighlighted = idx === langActiveIdx;
                          return (
                            <li
                              key={option.code}
                              role="option"
                              aria-selected={isSelected}
                              data-value={option.code}
                              className={`sen-combobox-option ${isSelected ? 'is-selected' : ''} ${
                                isHighlighted ? 'is-highlighted' : ''
                              }`}
                              onMouseEnter={() => {
                                setLangActiveIdx(idx);
                              }}
                              onClick={() => {
                                handleSelectLanguage(option.code);
                              }}
                            >
                              <div className="sen-combobox-option-text">
                                <span className="sen-combobox-option-label">{option.label}</span>
                                <span className="sen-combobox-option-detail">{option.detail}</span>
                              </div>
                              {isSelected ? <CheckIcon size={15} /> : null}
                            </li>
                          );
                        })}
                      </ul>
                    ) : null}
                  </div>
                </div>

                {modelDownloadProgress !== null || whisperInstalling ? (
                  <div className="sen-ob-progress-card">
                    <div className="sen-ob-progress-head">
                      <span className="sen-ob-row-title">
                        {locale === 'ru' ? 'Скачивание голосовой модели' : 'Preparing speech model'}
                      </span>
                      <bdi dir="ltr" className="sen-ob-pill sen-ob-pill--mono">
                        {Math.round(modelDownloadProgress ?? 0)}%
                      </bdi>
                    </div>
                    <div
                      className="sen-ob-meter-track"
                      role="progressbar"
                      aria-valuemin={0}
                      aria-valuemax={100}
                      aria-valuenow={Math.round(modelDownloadProgress ?? 0)}
                    >
                      <div
                        className="sen-ob-meter-fill"
                        style={{
                          transform: `scaleX(${Math.max(0, Math.min(1, (modelDownloadProgress ?? 0) / 100))})`,
                        }}
                      />
                    </div>
                  </div>
                ) : null}

                {!whisperState && !whisperInstalling && whisperError ? (
                  <DownloadErrorBanner
                    compact
                    component="whisper"
                    rawError={whisperError}
                    attemptCount={whisperFailureAttempts}
                    locale={locale}
                    testId="onboarding-whisper-download-error"
                    retryTestId="onboarding-whisper-retry-btn"
                    onRetry={() => {
                      if (onRetryWhisper) {
                        onRetryWhisper();
                      } else if (onInstallWhisper) {
                        onInstallWhisper();
                      }
                    }}
                  />
                ) : null}

                <div className="sen-ob-row">
                  <div className="sen-ob-row-main">
                    <div className="sen-ob-row-title">{tr.t('dictation.speech.engineStatus')}</div>
                    <div className="sen-ob-row-desc">
                      {vmReady && whisperState
                        ? isRu
                          ? 'Готово · Виртуальный компьютер запущен · Whisper установлен'
                          : 'Ready · Virtual Computer running · Whisper installed'
                        : !vmReady
                          ? tr.t('dictation.requiresVmHint')
                          : whisperError
                            ? isRu
                              ? 'Ошибка скачивания Whisper — офлайн-диктовка пока недоступна.'
                              : 'Whisper download failed — offline transcription is currently unavailable.'
                            : tr.t('dictation.requiresWhisperHint')}
                    </div>
                  </div>
                  <div className="sen-ob-row-action">
                    {!vmReady && onStartVmAndWhisper ? (
                      <button
                        type="button"
                        className="sen-ob-btn sen-ob-btn--primary sen-ob-btn--sm motion-snappy"
                        data-testid="start-vm-whisper-btn"
                        onClick={onStartVmAndWhisper}
                      >
                        <PlayIcon size={14} />
                        <span>{tr.t('dictation.wizard.startVmWhisper')}</span>
                      </button>
                    ) : null}
                    <button
                      type="button"
                      disabled={whisperState || whisperInstalling}
                      className={`sen-ob-btn sen-ob-btn--sm motion-snappy ${
                        whisperState ? 'sen-ob-btn--secondary' : 'sen-ob-btn--primary'
                      }`}
                      data-testid="install-whisper-btn"
                      onClick={() => {
                        if (whisperState || whisperInstalling) return;
                        if (whisperError && onRetryWhisper) {
                          onRetryWhisper();
                        } else if (onInstallWhisper) {
                          onInstallWhisper();
                        } else {
                          setWhisperState(true);
                        }
                      }}
                    >
                      {whisperState ? <CheckCircleIcon size={14} /> : <UpdatesDownloadIcon size={14} />}
                      <span>
                        {whisperState
                          ? isRu
                            ? tr.t('dictation.downloadedBadge')
                            : 'Installed'
                          : whisperInstalling
                            ? `${Math.round(modelDownloadProgress ?? 0)}%`
                            : whisperError
                              ? tr.t('common.retry')
                              : tr.t('dictation.installWhisperCta')}
                      </span>
                    </button>
                  </div>
                </div>
              </div>
            )}

            {currentStep === 'step4' && (
              <div className="sen-ob-stack" data-testid="onboarding-step-4">
                <LiveWaveformVisualizer
                  active={liveRecording || micTestActive}
                  subscribeMicLevel={subscribeMicLevel}
                  compact
                  quietLabel={
                    liveRecording ? tr.t('dictation.recordingSpeak') : tr.t('dictation.micReady')
                  }
                  speakingLabel={tr.t('dictation.voiceDetected')}
                  idleLabel={tr.t('dictation.clickToTalkHint')}
                  data-testid="onboarding-step4-waveform"
                />

                <div className="sen-ob-practice-box">
                  <div className="sen-ob-practice-head">
                    <span>
                      {isRu ? 'Нажмите ' : 'Press '}
                      <bdi dir="ltr" className="sen-kbd">
                        {formatShortcutDisplay(activeShortcut)}
                      </bdi>
                      {isRu ? ' или кнопку справа:' : ' or use the button below:'}
                    </span>
                    <div className="sen-ob-live-actions">
                      {onStartLiveMic && onStopLiveMic ? (
                        <button
                          type="button"
                          disabled={!liveRecording && !canTranscribe}
                          title={
                            !canTranscribe
                              ? !vmReady
                                ? tr.t('dictation.requiresVmHint')
                                : tr.t('dictation.requiresWhisperHint')
                              : undefined
                          }
                          className={`sen-ob-btn sen-ob-btn--sm motion-snappy ${
                            liveRecording ? 'sen-ob-btn--primary' : 'sen-ob-btn--secondary'
                          }`}
                          data-testid="dictation-live-mic-btn"
                          onClick={() => {
                            if (liveRecording) {
                              onStopLiveMic();
                            } else if (canTranscribe) {
                              onStartLiveMic();
                            }
                          }}
                        >
                          <MicIcon size={14} />
                          <span>
                            {liveRecording
                              ? tr.t('dictation.live.stopRecording')
                              : tr.t('dictation.wizard.startSpeaking')}
                          </span>
                        </button>
                      ) : null}
                      <button
                        type="button"
                        className="sen-ob-btn sen-ob-btn--secondary sen-ob-btn--sm motion-snappy"
                        data-testid="practice-simulate-btn"
                        onClick={handlePracticeSimulate}
                      >
                        <EyeIcon size={14} />
                        <span>{tr.t('dictation.wizard.testHud')}</span>
                      </button>
                    </div>
                  </div>

                  {!canTranscribe ? (
                    <div
                      className="sen-ob-status-banner"
                      role="status"
                      data-testid="onboarding-transcribe-blocked-hint"
                    >
                      <span>
                        {!vmReady
                          ? tr.t('dictation.requiresVmHint')
                          : tr.t('dictation.requiresWhisperHint')}
                      </span>
                      {onStartVmAndWhisper ? (
                        <div>
                          <button
                            type="button"
                            className="sen-ob-btn sen-ob-btn--primary sen-ob-btn--sm motion-snappy"
                            onClick={onStartVmAndWhisper}
                          >
                            <PlayIcon size={14} />
                            <span>
                              {!vmReady
                                ? tr.t('dictation.wizard.startVmWhisper')
                                : tr.t('dictation.installWhisperCta')}
                            </span>
                          </button>
                        </div>
                      ) : null}
                    </div>
                  ) : null}

                  <div className="sen-ob-mini-hud" data-testid="practice-mini-hud">
                    <FloatingDictationHud
                      inline
                      phase={liveRecording ? 'listening' : practiceHudPhase}
                      processingStyle="Flow"
                      rmsLevel={liveRecording ? Math.max(0.08, liveRmsLevel) : 0.55}
                      peakLevel={liveRecording ? Math.max(0.12, livePeakLevel) : 0.75}
                      committedText={
                        practiceHudPhase === 'transcribing'
                          ? practiceText || tr.t('onboarding.step4.sampleText')
                          : ''
                      }
                      volatileText=""
                      locale={locale}
                      lockedLocale={activeLanguage === 'auto' ? 'en-US' : activeLanguage}
                    />
                  </div>

                  <textarea
                    ref={practiceInputRef}
                    className="sen-ob-textarea"
                    rows={3}
                    aria-label={tr.t('onboarding.step4.title')}
                    data-testid="practice-textarea"
                    placeholder={tr.t('hud.preview.liveWordsHint')}
                    value={practiceText}
                    onChange={(event) => {
                      setPracticeText(event.target.value);
                    }}
                  />

                  {liveStatusMessage ? (
                    <div className="sen-ob-status-banner" role="status" data-testid="onboarding-live-status">
                      <span>{liveStatusMessage}</span>
                      {!vmReady && onStartVmAndWhisper ? (
                        <div>
                          <button
                            type="button"
                            className="sen-ob-btn sen-ob-btn--primary sen-ob-btn--sm motion-snappy"
                            onClick={onStartVmAndWhisper}
                          >
                            <PlayIcon size={14} />
                            <span>{tr.t('dictation.wizard.startVmWhisper')}</span>
                          </button>
                        </div>
                      ) : null}
                    </div>
                  ) : null}

                  <div className="sen-ob-hints" aria-live="polite">
                    <span
                      className={`sen-ob-pill ${activeHint === 'hold-longer' ? 'sen-ob-pill--warning' : ''}`}
                    >
                      {tr.t('onboarding.step4.hintHold')}
                    </span>
                    <span
                      className={`sen-ob-pill ${activeHint === 'speak-louder' ? 'sen-ob-pill--warning' : ''}`}
                    >
                      {tr.t('onboarding.step4.hintLouder')}
                    </span>
                    <span
                      className={`sen-ob-pill ${activeHint === 'success' ? 'sen-ob-pill--healthy' : ''}`}
                      data-testid="practice-success-hint"
                    >
                      {activeHint === 'success'
                        ? tr.t('onboarding.step4.hintSuccess')
                        : tr.t('hud.state.ready')}
                    </span>
                  </div>
                </div>
              </div>
            )}

            {currentStep === 'step5' && (
              <div className="sen-ob-ready-panel" data-testid="onboarding-step-5">
                <div className="sen-ob-ready-crest">
                  <ShieldCheckIcon size={28} />
                </div>
                <p className="sen-ob-ready-copy">
                  {tr.t('onboarding.step5.desc')}
                </p>
                <div className="sen-ob-ready-meta">
                  <span className="sen-ob-pill">
                    {tr.t('dictation.shortcut.triggerMode')}: {activeMode}
                  </span>
                  <span className="sen-ob-pill">
                    {tr.t('dictation.speech.engine')}: {speechEngines.find((e) => e.id === activeEngine)?.name ?? activeEngine}
                  </span>
                  <span className="sen-ob-pill">
                    {tr.t('dictation.primaryLanguage')}: {selectedLanguageOption.label}
                  </span>
                </div>
              </div>
            )}

            {currentStep === 'revoked-mid-use' && (
              <div className="sen-ob-revoked-panel" data-testid="onboarding-revoked-mid-use">
                <div className="sen-ob-alert-card">
                  <div className="sen-ob-alert-icon">
                    <ShieldAlertIcon size={18} />
                  </div>
                  <div className="sen-ob-alert-copy">
                    <div className="sen-ob-row-title">{tr.t('dictation.wizard.permissionRepair')}</div>
                    <div className="sen-ob-row-desc">
                      {tr.t('onboarding.revoked.desc')}
                    </div>
                  </div>
                </div>

                {repairError ? (
                  <div className="sen-ob-alert-banner" role="alert" data-testid="repair-error-msg">
                    {repairError}
                  </div>
                ) : repairAttempted ? (
                  <div className="sen-ob-repair-status" role="status" data-testid="repair-status-msg">
                    {isRu
                      ? 'Устаревшая запись разрешений очищена. Можно повторить проверку на шаге 2.'
                      : 'Stale permission database entry cleared. Ready to re-verify at Step 2.'}
                  </div>
                ) : null}

                <div className="sen-ob-revoked-actions">
                  <button
                    type="button"
                    className="sen-ob-btn sen-ob-btn--secondary motion-snappy"
                    data-testid="revoked-open-settings-btn"
                    onClick={() => {
                      onOpenOsSettings?.('accessibility');
                    }}
                  >
                    <span>{tr.t('dictation.permissions.openOsSettings')}</span>
                    <ExternalLinkIcon size={14} />
                  </button>
                  <button
                    type="button"
                    className="sen-ob-btn sen-ob-btn--primary motion-snappy"
                    data-testid="revoked-repair-btn"
                    onClick={() => {
                      setRepairError(null);
                      try {
                        const result = onRepairStalePermission?.() as unknown;
                        if (
                          result !== null &&
                          result !== undefined &&
                          typeof (result as PromiseLike<unknown>).then === 'function'
                        ) {
                          void Promise.resolve(result)
                            .then(() => {
                              setRepairAttempted(true);
                            })
                            .catch((err: unknown) => {
                              setRepairAttempted(false);
                              setRepairError(err instanceof Error ? err.message : String(err));
                            });
                        } else {
                          setRepairAttempted(true);
                        }
                      } catch (err: unknown) {
                        setRepairAttempted(false);
                        setRepairError(err instanceof Error ? err.message : String(err));
                      }
                    }}
                  >
                    <RefreshIcon size={14} />
                    <span>{tr.t('dictation.wizard.repairRelaunch')}</span>
                  </button>
                </div>
              </div>
            )}
            </div>
          </div>

          <footer className="sen-ob-footer" data-is-rtl={isRtl ? 'true' : 'false'}>
            {currentStep === 'step1' && (
              <>
                <button
                  type="button"
                  className="sen-ob-btn sen-ob-btn--ghost motion-snappy"
                  data-testid="onboarding-dismiss-btn"
                  onClick={onDismiss}
                >
                  {tr.t('common.notNow')}
                </button>
                <div className="sen-ob-dots" aria-label={tr.t('nav.screen.onboarding')}>
                  {stepSeq.map((s, idx) => (
                    <span
                      key={s}
                      className={`sen-ob-dot ${idx === 0 ? 'is-active' : ''}`}
                      aria-current={idx === 0 ? 'step' : undefined}
                    />
                  ))}
                </div>
                <button
                  type="button"
                  className="sen-ob-btn sen-ob-btn--primary motion-snappy"
                  data-testid="onboarding-continue-btn"
                  onClick={() => {
                    goToStep('step2');
                  }}
                >
                  <span>{tr.t('dictation.wizard.continue')}</span>
                  <ChevronRightIcon size={15} />
                </button>
              </>
            )}

            {currentStep === 'step2' && (
              <>
                <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
                  <button
                    type="button"
                    className="sen-ob-btn sen-ob-btn--secondary motion-snappy"
                    data-testid="onboarding-back-btn"
                    onClick={() => {
                      goToStep('step1');
                    }}
                  >
                    <ChevronLeftIcon size={15} />
                    <span>{tr.t('dictation.wizard.back')}</span>
                  </button>
                  <button
                    type="button"
                    className="sen-ob-btn sen-ob-btn--ghost motion-snappy"
                    data-testid="onboarding-dismiss-btn"
                    onClick={onDismiss}
                  >
                    {tr.t('common.dismiss')}
                  </button>
                </div>
                <div className="sen-ob-dots" aria-label={tr.t('nav.screen.onboarding')}>
                  {stepSeq.map((s, idx) => (
                    <span
                      key={s}
                      className={`sen-ob-dot ${idx === 1 ? 'is-active' : idx < 1 ? 'is-done' : ''}`}
                      aria-current={idx === 1 ? 'step' : undefined}
                    />
                  ))}
                </div>
                <button
                  type="button"
                  className="sen-ob-btn sen-ob-btn--primary motion-snappy"
                  disabled={!bothRequiredGranted}
                  data-testid="onboarding-continue-btn"
                  onClick={() => {
                    goToStep('step3');
                  }}
                >
                  <span>{bothRequiredGranted ? tr.t('dictation.wizard.continue') : tr.t('onboarding.step2.waiting')}</span>
                  {bothRequiredGranted ? <ChevronRightIcon size={15} /> : null}
                </button>
              </>
            )}

            {currentStep === 'step3' && (
              <>
                <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
                  <button
                    type="button"
                    className="sen-ob-btn sen-ob-btn--secondary motion-snappy"
                    data-testid="onboarding-back-btn"
                    onClick={() => {
                      goToStep('step2');
                    }}
                  >
                    <ChevronLeftIcon size={15} />
                    <span>{tr.t('dictation.wizard.back')}</span>
                  </button>
                  <button
                    type="button"
                    className="sen-ob-btn sen-ob-btn--ghost motion-snappy"
                    data-testid="onboarding-dismiss-btn"
                    onClick={onDismiss}
                  >
                    {tr.t('common.dismiss')}
                  </button>
                </div>
                <div className="sen-ob-dots" aria-label={tr.t('nav.screen.onboarding')}>
                  {stepSeq.map((s, idx) => (
                    <span
                      key={s}
                      className={`sen-ob-dot ${idx === 2 ? 'is-active' : idx < 2 ? 'is-done' : ''}`}
                      aria-current={idx === 2 ? 'step' : undefined}
                    />
                  ))}
                </div>
                <button
                  type="button"
                  className="sen-ob-btn sen-ob-btn--primary motion-snappy"
                  data-testid="onboarding-continue-btn"
                  onClick={() => {
                    goToStep('step4');
                  }}
                >
                  <span>{tr.t('dictation.wizard.continue')}</span>
                  <ChevronRightIcon size={15} />
                </button>
              </>
            )}

            {currentStep === 'step4' && (
              <>
                <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
                  <button
                    type="button"
                    className="sen-ob-btn sen-ob-btn--secondary motion-snappy"
                    data-testid="onboarding-back-btn"
                    onClick={() => {
                      goToStep('step3');
                    }}
                  >
                    <ChevronLeftIcon size={15} />
                    <span>{tr.t('dictation.wizard.back')}</span>
                  </button>
                  <button
                    type="button"
                    className="sen-ob-btn sen-ob-btn--ghost motion-snappy"
                    data-testid="onboarding-dismiss-btn"
                    onClick={onDismiss}
                  >
                    {tr.t('common.dismiss')}
                  </button>
                </div>
                <div className="sen-ob-dots" aria-label={tr.t('nav.screen.onboarding')}>
                  {stepSeq.map((s, idx) => (
                    <span
                      key={s}
                      className={`sen-ob-dot ${idx === 3 ? 'is-active' : idx < 3 ? 'is-done' : ''}`}
                      aria-current={idx === 3 ? 'step' : undefined}
                    />
                  ))}
                </div>
                {interactiveFlow ? (
                  <button
                    type="button"
                    className="sen-ob-btn sen-ob-btn--primary motion-snappy"
                    data-testid="onboarding-finish-btn"
                    onClick={onFinish}
                  >
                    <CheckCircleIcon size={14} />
                    <span>{tr.t('dictation.guide.step4DoneBtn')}</span>
                  </button>
                ) : (
                  <button
                    type="button"
                    className="sen-ob-btn sen-ob-btn--primary motion-snappy"
                    data-testid="onboarding-continue-btn"
                    onClick={() => {
                      goToStep('step5');
                    }}
                  >
                    <span>{tr.t('dictation.wizard.continue')}</span>
                    <ChevronRightIcon size={15} />
                  </button>
                )}
              </>
            )}

            {currentStep === 'step5' && (
              <>
                <button
                  type="button"
                  className="sen-ob-btn sen-ob-btn--secondary motion-snappy"
                  data-testid="onboarding-try-again-btn"
                  onClick={() => {
                    goToStep('step4');
                  }}
                >
                  <ChevronLeftIcon size={15} />
                  <span>{tr.t('dictation.wizard.tryAgain')}</span>
                </button>
                <div className="sen-ob-dots" aria-label={tr.t('nav.screen.onboarding')}>
                  {stepSeq.map((s, idx) => (
                    <span
                      key={s}
                      className={`sen-ob-dot ${idx === 4 ? 'is-active' : 'is-done'}`}
                      aria-current={idx === 4 ? 'step' : undefined}
                    />
                  ))}
                </div>
                <button
                  type="button"
                  className="sen-ob-btn sen-ob-btn--primary motion-snappy"
                  data-testid="onboarding-finish-btn"
                  onClick={onFinish}
                >
                  <CheckCircleIcon size={14} />
                  <span>{tr.t('dictation.wizard.finish')}</span>
                </button>
              </>
            )}

            {currentStep === 'revoked-mid-use' && (
              <>
                <button
                  type="button"
                  className="sen-ob-btn sen-ob-btn--ghost motion-snappy"
                  data-testid="onboarding-dismiss-btn"
                  onClick={onDismiss}
                >
                  {tr.t('common.dismiss')}
                </button>
                <span className="sen-ob-pill">
                  {tr.t('onboarding.stepBadge', { current: 2, total: stepSeq.length })}
                </span>
                <button
                  type="button"
                  className="sen-ob-btn sen-ob-btn--secondary motion-snappy"
                  data-testid="onboarding-back-to-step2-btn"
                  onClick={() => {
                    goToStep('step2');
                  }}
                >
                  <ChevronLeftIcon size={15} />
                  <span>{tr.t('dictation.wizard.back')}</span>
                </button>
              </>
            )}
          </footer>
        </div>

        {currentStep === 'step2' ? (
          <PermissionGuideOverlay
            visible={guideOpen}
            locale={locale}
            targetPermission={guideTarget}
            granted={bothRequiredGranted}
            timeoutSeconds={permissionGuideTimeoutSeconds}
            onOpenOsSettings={onOpenOsSettings}
            onAutoDismiss={() => {
              setGuideOpen(false);
            }}
            onClose={() => {
              setGuideOpen(false);
            }}
          />
        ) : null}
      </div>
    </section>
  );
}
