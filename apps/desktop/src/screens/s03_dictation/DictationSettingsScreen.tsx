import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { createTranslator, getDirection, type Translator } from '@dictator-liberated/i18n';
import {
  SCREEN_STATE_INVENTORY,
  useBridge,
  type AudioInputDeviceInfo,
  type DictationShortcutStatus,
  type DictationStateId,
  type HudSnapPosition,
  type MicLevelSample,
  type VoiceShortcutTarget,
} from '../../bridge';
import {
  Badge,
  Button,
  Card,
  ChatBubbleIcon,
  CheckIcon,
  ComputerVmIcon,
  CopyIcon,
  DownloadErrorBanner,
  Keycap,
  LinkIcon,
  Meter,
  MicIcon,
  ModalSheet,
  PlayIcon,
  RefreshIcon,
  SearchablePicker,
  SectionHeader,
  SegmentedControl,
  SelectMenu,
  SettingRow,
  ShieldCheckIcon,
  SlidersIcon,
  Slider,
  SparkleIcon,
  StopSquareIcon,
  Switch,
  TerminalIcon,
  UpdatesDownloadIcon,
  WarningTriangleIcon,
  WaveformIcon,
} from '../../components/ui';
import {
  LiveWaveformVisualizer,
} from '../../components/ui/LiveWaveformVisualizer';
import {
  DictationOnboardingWizard,
  ShortcutRecorder,
  type ModifierSide,
  type OnboardingStep,
  type ShortcutMode,
  type SpeechEngineId,
} from '../../components/onboarding';
import { HudPositionPicker } from './HudPositionPicker';
import { isComponentStrictlyInstalled } from '../../utils/downloadErrors';
import '../s01_s08_styles.css';

function tFallback(
  tr: { readonly t: (key: never) => string },
  key: string,
  fallback: string,
): string {
  const res = tr.t(key as never);
  return res === key ? fallback : res;
}

function resolveDictationStateLabel(state: DictationStateId, tr: Translator): string {
  switch (state) {
    case 'disabled':
      return tr.t('common.disabled');
    case 'ready':
      return tr.t('common.ready');
    case 'mode-variants':
      return tr.t('dictation.shortcutBehavior');
    case 'mic-expanded':
      return tr.t('dictation.options.title');
    case 'cleanup-policy':
      return tr.t('dictation.aiCleanupPolicy');
    case 'diagnostics-lab':
      return tr.t('dictation.diag.labTitle');
  }
}

export interface DictationSettingsScreenProps {
  readonly debugStates?: boolean;
}

export function DictationSettingsScreen({ debugStates }: DictationSettingsScreenProps = {}) {
  const { bridge, snapshot, runAction, pushToast } = useBridge();
  const extBridge = bridge;
  const tr = useMemo(() => createTranslator(snapshot.locale), [snapshot.locale]);
  const isRu = snapshot.locale === 'ru';
  const dir = getDirection(snapshot.locale);
  const showDebugBar =
    debugStates ??
    (import.meta.env.DEV &&
      typeof window !== 'undefined' &&
      new URLSearchParams(window.location.search).get('debug') === '1');

  const activeState = snapshot.activeStates['screen-dictation'];
  const dict = snapshot.dictation;
  const [langPickerOpen, setLangPickerOpen] = useState(false);
  const [devices, setDevices] = useState<readonly AudioInputDeviceInfo[]>([]);
  const [devicesLoading, setDevicesLoading] = useState(false);
  const [micTestActive, setMicTestActive] = useState(false);
  const [liveRecording, setLiveRecording] = useState(false);
  const [liveResult, setLiveResult] = useState<{
    readonly ok: boolean;
    readonly transcript: string | null;
    readonly statusMessage: string;
  } | null>(null);
  const [shortcutStatus, setShortcutStatus] = useState<DictationShortcutStatus | null>(null);
  const [setupGuideOpen, setSetupGuideOpen] = useState(false);
  const [guideStep, setGuideStep] = useState<OnboardingStep>('step1');
  const [guideLiveRecording, setGuideLiveRecording] = useState(false);
  const [guideLiveRmsLevel, setGuideLiveRmsLevel] = useState(0);
  const [guideLivePeakLevel, setGuideLivePeakLevel] = useState(0);
  const [guideLiveStatusMessage, setGuideLiveStatusMessage] = useState<string | null>(null);
  const [guideLiveTranscript, setGuideLiveTranscript] = useState<string | undefined>(undefined);

  const whisperAddon = snapshot.plugins.vmAddons.find((a) => a.id === 'whisper');
  const isWhisperInstalled = isComponentStrictlyInstalled(whisperAddon, dict.whisperInstalled);
  const whisperInstalling = snapshot.plugins.activeInstall?.addonId === 'whisper';
  const whisperError =
    !isWhisperInstalled && !whisperInstalling ? (whisperAddon?.backoffNote ?? null) : null;
  const activeProviderLabel = useMemo(() => {
    const active = snapshot.models.accounts.find((a) => a.active || a.connected);
    return active?.displayName ?? null;
  }, [snapshot.models.accounts]);

  const handleError = useCallback(
    (err: unknown) => {
      pushToast({
        id: `dictation-err-${Date.now()}`,
        text: err instanceof Error ? err.message : String(err),
        tone: 'error',
      });
    },
    [pushToast],
  );

  const notifyToast = useCallback(
    (key: 'toast.settingsSaved' | 'toast.settingApplied' | 'toast.pluginInstallStarted' = 'toast.settingsSaved') => {
      pushToast({
        id: `dictation-ok-${Date.now()}`,
        text: tr.t(key),
        tone: 'success',
      });
    },
    [pushToast, tr],
  );

  const canTranscribe = snapshot.vm.phase === 'Ready' && isWhisperInstalled;

  const refreshDevices = useCallback(() => {
    if (!extBridge.listAudioDevices) return;
    setDevicesLoading(true);
    void extBridge
      .listAudioDevices()
      .then((list) => {
        setDevices(list);
      })
      .catch(() => undefined)
      .finally(() => {
        setDevicesLoading(false);
      });
  }, [extBridge]);

  useEffect(() => {
    refreshDevices();
    if (extBridge.getDictationShortcutStatus) {
      void extBridge
        .getDictationShortcutStatus()
        .then((st) => {
          setShortcutStatus(st);
        })
        .catch(() => undefined);
    }
  }, [extBridge, refreshDevices]);

  // Manage Mic Monitor lifecycle cleanly
  useEffect(() => {
    if (!micTestActive) {
      return undefined;
    }
    if (extBridge.startMicMonitor) {
      void extBridge.startMicMonitor(dict.inputDeviceId).catch((err: unknown) => {
        setMicTestActive(false);
        handleError(err);
      });
    }
    return () => {
      if (extBridge.stopMicMonitor) {
        void extBridge.stopMicMonitor().catch(() => undefined);
      }
    };
  }, [micTestActive, dict.inputDeviceId, extBridge, handleError]);

  const liveRecordingRef = useRef(liveRecording);
  liveRecordingRef.current = liveRecording;
  const guideLiveRecordingRef = useRef(guideLiveRecording);
  guideLiveRecordingRef.current = guideLiveRecording;
  const micTestActiveRef = useRef(micTestActive);
  micTestActiveRef.current = micTestActive;

  useEffect(() => {
    return () => {
      if ((liveRecordingRef.current || guideLiveRecordingRef.current) && extBridge.stopLiveDictation) {
        void extBridge.stopLiveDictation(false).catch(() => undefined);
      }
    };
  }, [extBridge]);

  // Manage PipeWire mic monitor for the Interactive Setup Guide modal (Step 1 & Step 4)
  useEffect(() => {
    const shouldMonitor = setupGuideOpen && (guideStep === 'step1' || guideStep === 'step4');
    if (!shouldMonitor) {
      return undefined;
    }
    let cancelled = false;
    if (extBridge.startMicMonitor) {
      void extBridge.startMicMonitor(dict.inputDeviceId).catch(() => undefined);
    }
    const unsub = extBridge.onMicLevel?.((sample) => {
      if (!cancelled) {
        setGuideLiveRmsLevel(sample.level);
        setGuideLivePeakLevel(sample.peak);
      }
    });
    return () => {
      cancelled = true;
      unsub?.();
      if (!micTestActiveRef.current && extBridge.stopMicMonitor) {
        void extBridge.stopMicMonitor().catch(() => undefined);
      }
    };
  }, [setupGuideOpen, guideStep, dict.inputDeviceId, extBridge]);

  const closeSetupGuide = useCallback(() => {
    if (guideLiveRecordingRef.current && extBridge.stopLiveDictation) {
      setGuideLiveRecording(false);
      void extBridge.stopLiveDictation(false).catch(() => undefined);
    }
    setSetupGuideOpen(false);
  }, [extBridge]);

  const subscribeMicLevel = useCallback(
    (handler: (sample: MicLevelSample) => void) => {
      if (!extBridge.onMicLevel) {
        return () => undefined;
      }
      return extBridge.onMicLevel(handler);
    },
    [extBridge],
  );

  const engineOptions: readonly { value: SpeechEngineId; label: string; detail: string }[] = [
    {
      value: 'vm-whisper',
      label: tr.t('dictation.speech.engineWhisper'),
      detail: isRu ? 'Офлайн в виртуальном компьютере' : 'Offline in Virtual Computer',
    },
    {
      value: 'auto',
      label: tr.t('dictation.speech.engineAuto'),
      detail: isRu
        ? 'Автоматически выбирает лучший локальный вариант'
        : 'Auto Local — picks the best local option',
    },
  ];

  const languageOptions = useMemo(
    () => [
      {
        value: 'auto',
        label: tr.t('dictation.speech.languageAuto'),
        detail: isRu ? 'Автоопределение (99 языков, вкл. Русский)' : 'Auto-detect (99 languages incl. Русский)',
      },
      { value: 'ru-RU', label: 'Русский (RU)', detail: 'ru · Русский' },
      { value: 'en-US', label: 'English (US)', detail: 'en · English' },
      { value: 'uk-UA', label: 'Українська (UK)', detail: 'uk · Українська' },
      { value: 'de-DE', label: 'Deutsch (DE)', detail: 'de · Deutsch' },
      { value: 'fr-FR', label: 'Français (FR)', detail: 'fr · Français' },
      { value: 'es-ES', label: 'Español (ES)', detail: 'es · Español' },
      { value: 'it-IT', label: 'Italiano (IT)', detail: 'it · Italiano' },
      { value: 'pt-BR', label: 'Português (PT)', detail: 'pt · Português' },
      { value: 'pl-PL', label: 'Polski (PL)', detail: 'pl · Polski' },
      { value: 'tr-TR', label: 'Türkçe (TR)', detail: 'tr · Türkçe' },
      { value: 'fa-IR', label: 'فارسی (FA)', detail: 'fa · RTL' },
      { value: 'zh-CN', label: '中文 (ZH)', detail: 'zh · 中文' },
      { value: 'ja-JP', label: '日本語 (JA)', detail: 'ja · 日本語' },
      { value: 'ko-KR', label: '한국어 (KO)', detail: 'ko · 한국어' },
    ],
    [tr, isRu],
  );

  const activeWhisperModel = dict.whisperModel ?? 'base';
  const downloadedModels = useMemo(() => {
    if (dict.downloadedWhisperModels && dict.downloadedWhisperModels.length > 0) {
      return dict.downloadedWhisperModels;
    }
    if (isWhisperInstalled) {
      return [dict.activeWhisperModel || activeWhisperModel];
    }
    return [];
  }, [dict.downloadedWhisperModels, dict.activeWhisperModel, isWhisperInstalled, activeWhisperModel]);

  const appliedWhisperModel =
    dict.activeWhisperModel || (isWhisperInstalled ? activeWhisperModel : null);

  const whisperModelOptions = useMemo(() => {
    const isBaseDownloaded = downloadedModels.includes('base');
    const isSmallDownloaded = downloadedModels.includes('small');
    const isMediumDownloaded = downloadedModels.includes('medium');
    return [
      {
        value: 'base' as const,
        label: tr.t('dictation.whisperBase'),
        detail: isBaseDownloaded ? tr.t('dictation.downloadedBadge') : tr.t('dictation.whisperBaseSize'),
      },
      {
        value: 'small' as const,
        label: tr.t('dictation.whisperSmall'),
        detail: isSmallDownloaded ? tr.t('dictation.downloadedBadge') : tr.t('dictation.whisperSmallSize'),
      },
      {
        value: 'medium' as const,
        label: tr.t('dictation.whisperMedium'),
        detail: isMediumDownloaded ? tr.t('dictation.downloadedBadge') : tr.t('dictation.whisperMediumSize'),
      },
    ];
  }, [downloadedModels, tr]);

  const whisperLanguagePackCatalog = useMemo(
    () => [
      { code: 'ru', label: 'Русский', tag: 'RU' },
      { code: 'en', label: 'English', tag: 'EN' },
      { code: 'uk', label: 'Українська', tag: 'UK' },
      { code: 'de', label: 'Deutsch', tag: 'DE' },
      { code: 'fr', label: 'Français', tag: 'FR' },
      { code: 'es', label: 'Español', tag: 'ES' },
      { code: 'it', label: 'Italiano', tag: 'IT' },
      { code: 'pt', label: 'Português', tag: 'PT' },
      { code: 'pl', label: 'Polski', tag: 'PL' },
      { code: 'tr', label: 'Türkçe', tag: 'TR' },
      { code: 'fa', label: 'فارسی', tag: 'FA' },
      { code: 'zh', label: '中文', tag: 'ZH' },
      { code: 'ja', label: '日本語', tag: 'JA' },
    ],
    [],
  );

  const activeWhisperPacks = useMemo(() => {
    const raw = dict.whisperLanguagePacks;
    if (raw && raw.length > 0) {
      return raw;
    }
    return ['ru', 'en'];
  }, [dict.whisperLanguagePacks]);

  const handleToggleWhisperLangPack = useCallback(
    (code: string) => {
      const exists = activeWhisperPacks.includes(code);
      const nextLangs = exists
        ? activeWhisperPacks.length > 1
          ? activeWhisperPacks.filter((c) => c !== code)
          : activeWhisperPacks
        : [...activeWhisperPacks, code];
      void runAction((b) =>
        b.updateDictationConfig({
          whisperLanguagePacks: nextLangs,
        }),
      )
        .then(() => {
          notifyToast('toast.settingsSaved');
        })
        .catch(handleError);
    },
    [activeWhisperPacks, handleError, notifyToast, runAction],
  );

  const micDeviceOptions = useMemo(() => {
    const base = [
      {
        value: 'auto-builtin',
        label: tr.t('dictation.systemDefaultMic'),
        detail: devicesLoading
          ? tFallback(tr, 'dictation.live.devicesLoading', 'Detecting microphones…')
          : tr.t('dictation.systemDefaultMicHint'),
      },
    ];
    for (const dev of devices) {
      if (dev.uid === 'auto-builtin') continue;
      base.push({
        value: dev.uid,
        label: dev.name,
        detail: `${dev.transport}${dev.isDefault ? ` · ${tr.t('dictation.defaultBadge')}` : ''}`,
      });
    }
    return base;
  }, [devices, devicesLoading, tr]);

  const activeHudSnapPosition: HudSnapPosition = useMemo(() => {
    if (dict.hudSnapPosition) return dict.hudSnapPosition;
    return dict.hudPosition === 'top' ? 'top-center' : 'bottom-center';
  }, [dict.hudSnapPosition, dict.hudPosition]);

  const handlePreviewHud = useCallback(() => {
    if (extBridge.previewDictationHud) {
      void extBridge.previewDictationHud().catch(handleError);
    } else {
      void runAction((b) => b.triggerDictationTest('listening')).catch(handleError);
    }
  }, [extBridge, handleError, runAction]);

  const handleSelectHudSnap = useCallback(
    (zone: HudSnapPosition) => {
      void runAction((b) =>
        b.updateDictationConfig({
          hudSnapPosition: zone,
          hudPosition: zone.startsWith('top') ? 'top' : 'bottom',
        }),
      )
        .then(() => {
          notifyToast('toast.settingApplied');
        })
        .catch(handleError);
    },
    [handleError, notifyToast, runAction],
  );

  const showOptionsExpanded = activeState === 'mic-expanded';
  const manualSnippet = shortcutStatus?.manualSnippet?.trim() || '';
  const shortcutBadgeLabel =
    shortcutStatus?.backend === 'system' && shortcutStatus.active
      ? tr.t('desktopSettings.shortcut.activeStatus')
      : shortcutStatus?.backend === 'portal' && shortcutStatus.active
        ? tr.t('dictation.guide.step2PortalActive')
        : tr.t('desktopSettings.shortcut.inAppStatus');

  const copyText = (text: string, toastLabel?: string) => {
    const clip = typeof navigator !== 'undefined' ? navigator.clipboard : undefined;
    if (clip) {
      void clip.writeText(text).catch(() => undefined);
    }
    pushToast({
      id: `copy-${Date.now()}`,
      text: toastLabel ?? tr.t('common.copied'),
      tone: 'success',
    });
  };

  const handleToggleLiveMic = () => {
    if (liveRecording) {
      setLiveRecording(false);
      if (!extBridge.stopLiveDictation) return;
      void extBridge
        .stopLiveDictation(false)
        .then((res) => {
          setLiveResult({
            ok: res.ok,
            transcript: res.transcript,
            statusMessage:
              res.statusMessage ||
              (res.ok
                ? tr.t('dictation.transcriptionComplete')
                : tr.t('dictation.live.noVmWhisperNotice')),
          });
        })
        .catch(handleError);
    } else {
      if (!canTranscribe) return;
      setLiveResult(null);
      setLiveRecording(true);
      if (extBridge.startLiveDictation) {
        void extBridge.startLiveDictation(dict.inputDeviceId, false).catch((err: unknown) => {
          setLiveRecording(false);
          handleError(err);
        });
      }
    }
  };

  const renderMicrophoneTestCard = () => (
    <Card data-layer="DictationMicrophoneTestCard" data-testid="dictation-mic-test-card">
      <SectionHeader
        icon={<MicIcon size={16} />}
        title={tr.t('dictation.micTestTitle')}
        subtitle={
          canTranscribe ? tr.t('dictation.clickToTalkHint') : tr.t('dictation.micTestOnlyHint')
        }
        actions={
          <div style={{ display: 'inline-flex', gap: 6, flexWrap: 'wrap' }}>
            <Button
              size="sm"
              variant={micTestActive ? 'primary' : 'secondary'}
              icon={micTestActive ? <StopSquareIcon size={14} /> : <MicIcon size={14} />}
              data-testid="dictation-mic-test-btn"
              onClick={() => {
                setMicTestActive((prev) => !prev);
              }}
            >
              {micTestActive ? tr.t('dictation.stopTest') : tr.t('dictation.testMic')}
            </Button>
            <Button
              size="sm"
              variant={liveRecording ? 'destructive' : 'primary'}
              icon={liveRecording ? <StopSquareIcon size={14} /> : <MicIcon size={14} />}
              disabled={!liveRecording && !canTranscribe}
              title={
                !canTranscribe
                  ? snapshot.vm.phase !== 'Ready'
                    ? tr.t('dictation.requiresVmHint')
                    : tr.t('dictation.requiresWhisperHint')
                  : undefined
              }
              data-testid="dictation-live-mic-btn"
              onClick={handleToggleLiveMic}
            >
              {liveRecording
                ? tr.t('dictation.live.stopRecording')
                : tr.t('dictation.live.startRecording')}
            </Button>
          </div>
        }
      />

      {!canTranscribe ? (
        <Card variant="subtle" data-testid="dictation-transcribe-blocked-hint">
          <div
            style={{
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'space-between',
              gap: 10,
              flexWrap: 'wrap',
            }}
          >
            <span style={{ fontSize: 12.5, color: 'var(--text-secondary)', flex: '1 1 240px' }}>
              {snapshot.vm.phase !== 'Ready'
                ? tr.t('dictation.requiresVmHint')
                : tr.t('dictation.requiresWhisperHint')}
            </span>
            {snapshot.vm.phase !== 'Ready' ? (
              <Button
                size="sm"
                variant="secondary"
                icon={<ComputerVmIcon size={14} />}
                data-testid="dictation-blocked-open-computer-btn"
                onClick={() => {
                  void runAction((b) => b.navigate('screen-computer')).catch(handleError);
                }}
              >
                {tr.t('dictation.openComputer')}
              </Button>
            ) : (
              <Button
                size="sm"
                variant="primary"
                icon={<UpdatesDownloadIcon size={14} />}
                disabled={whisperInstalling}
                data-testid="dictation-blocked-install-whisper-btn"
                onClick={() => {
                  void runAction((b) => b.installPlugin('whisper'))
                    .then(() => {
                      notifyToast('toast.pluginInstallStarted');
                    })
                    .catch(handleError);
                }}
              >
                {tr.t('dictation.installWhisperCta')}
              </Button>
            )}
          </div>
        </Card>
      ) : null}

      <SettingRow
        icon={<MicIcon size={15} />}
        title={tr.t('dictation.options.inputDevice')}
        description={tr.t('dictation.systemDefaultMicHint')}
        actions={
          <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
            <SelectMenu
              ariaLabel={tr.t('dictation.options.inputDevice')}
              value={dict.inputDeviceId}
              options={micDeviceOptions}
              data-testid="dictation-mic-device-select"
              onChange={(inputDeviceId) => {
                void runAction((b) => b.updateDictationConfig({ inputDeviceId }))
                  .then(() => {
                    notifyToast('toast.settingsSaved');
                  })
                  .catch(handleError);
              }}
            />
            <Button
              size="sm"
              icon={<RefreshIcon size={14} />}
              aria-label={tr.t('common.refresh')}
              onClick={refreshDevices}
            >
              {tr.t('common.refresh')}
            </Button>
          </div>
        }
      />

      <LiveWaveformVisualizer
        active={micTestActive || liveRecording}
        subscribeMicLevel={subscribeMicLevel}
        quietLabel={
          liveRecording ? tr.t('dictation.recordingSpeak') : tr.t('dictation.listeningPrompt')
        }
        speakingLabel={tr.t('dictation.voiceDetected')}
        idleLabel={
          canTranscribe ? tr.t('dictation.clickToTalkHint') : tr.t('dictation.micTestOnlyHint')
        }
        data-testid="dictation-settings-waveform"
      />

      {liveResult ? (
        <Card variant={liveResult.ok ? 'subtle' : 'alert'} data-testid="dictation-live-result">
          <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8, flexWrap: 'wrap' }}>
            <div style={{ display: 'flex', flexDirection: 'column', gap: 3, flex: '1 1 240px' }}>
              <strong style={{ fontSize: 13 }}>
                {liveResult.ok && liveResult.transcript ? liveResult.transcript : liveResult.statusMessage}
              </strong>
              {liveResult.ok && liveResult.transcript && liveResult.statusMessage ? (
                <span style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
                  {liveResult.statusMessage}
                </span>
              ) : null}
            </div>
            <div style={{ display: 'inline-flex', gap: 6 }}>
              {liveResult.ok && liveResult.transcript ? (
                <Button
                  size="sm"
                  icon={<CopyIcon size={14} />}
                  onClick={() => {
                    copyText(liveResult.transcript ?? '');
                  }}
                >
                  {tr.t('common.copy')}
                </Button>
              ) : (
                <Button
                  size="sm"
                  icon={<ComputerVmIcon size={14} />}
                  onClick={() => {
                    void runAction((b) => b.navigate('screen-computer')).catch(handleError);
                  }}
                >
                  {tr.t('dictation.openComputer')}
                </Button>
              )}
            </div>
          </div>
        </Card>
      ) : null}
    </Card>
  );

  return (
    <div
      className="sen-screen-root"
      data-layer="Screen_DictationSettings"
      data-state={activeState}
      data-testid="screen-dictation"
      dir={dir}
      lang={snapshot.locale}
    >
      {showDebugBar ? (
        <div className="sen-screen-statebar">
          <span className="sen-screen-statebar-title">
            <MicIcon size={15} />
            <span>{tr.t('nav.screen.dictation')}</span>
            <Badge mono>{activeState}</Badge>
          </span>
          <SegmentedControl
            ariaLabel={tr.t('nav.screen.dictation')}
            value={activeState}
            data-testid="dictation-state-switcher"
            onChange={(next) => {
              void runAction((b) => b.setScreenState('screen-dictation', next)).catch(handleError);
            }}
            options={SCREEN_STATE_INVENTORY['screen-dictation'].map((s) => ({
              value: s,
              label: resolveDictationStateLabel(s, tr),
            }))}
          />
        </div>
      ) : null}

      {/* Master Enable Card (Never blocked behind incomplete wizard!) */}
      <Card data-layer="DictationMasterCard" data-testid="dictation-master-card">
        <SectionHeader
          icon={<MicIcon size={16} />}
          title={tr.t('dictation.master.title')}
          subtitle={
            dict.enabled
              ? tr.t('dictation.enabledSubtitle')
              : tr.t('dictation.master.descIncomplete')
          }
          actions={
            <div style={{ display: 'inline-flex', alignItems: 'center', gap: 10 }}>
              <Switch
                checked={dict.enabled}
                label={tr.t('dictation.master.title')}
                data-testid="dictation-master-switch"
                onChange={(checked) => {
                  void runAction((b) => b.updateDictationConfig({ enabled: checked }))
                    .then(() => {
                      notifyToast('toast.settingsSaved');
                    })
                    .catch(handleError);
                }}
              />
              <Button
                size="sm"
                variant={dict.onboardingComplete ? 'secondary' : 'primary'}
                icon={<SparkleIcon size={14} />}
                data-testid="dictation-start-onboarding-btn"
                onClick={() => {
                  setGuideStep('step1');
                  setGuideLiveStatusMessage(null);
                  setGuideLiveTranscript(undefined);
                  setSetupGuideOpen(true);
                }}
              >
                {tr.t('dictation.setupGuideBtn')}
              </Button>
            </div>
          }
        />
      </Card>

      {/* Disabled State: Microphone Test + Permissions Card */}
      {activeState === 'disabled' && (
        <>
          {renderMicrophoneTestCard()}
          <Card variant="alert" data-layer="DictationPermissionsNeededCard" data-testid="dictation-permissions-card">
            <SectionHeader
              icon={<ShieldCheckIcon size={16} />}
              title={tr.t('dictation.permissions.title')}
            />
            <SettingRow
              icon={<MicIcon size={15} />}
              title={tr.t('dictation.permissions.micTitle')}
              description={tr.t('dictation.permissions.micDesc')}
              actions={
                <div style={{ display: 'inline-flex', gap: 6 }}>
                  <Badge tone={dict.microphoneStatus === 'granted' ? 'healthy' : 'warning'}>
                    {dict.microphoneStatus === 'granted' ? tr.t('common.granted') : tr.t('common.missing')}
                  </Badge>
                  <Button
                    size="sm"
                    variant="primary"
                    icon={<CheckIcon size={14} />}
                    onClick={() => {
                      void runAction((b) => b.grantPermission('microphone'))
                        .then(() => {
                          notifyToast('toast.settingApplied');
                        })
                        .catch(handleError);
                    }}
                  >
                    {tr.t('common.grant')}
                  </Button>
                  <Button
                    size="sm"
                    onClick={() => {
                      void runAction((b) => b.grantPermission('microphone')).catch(handleError);
                    }}
                  >
                    {tr.t('dictation.permissions.openOsSettings')}
                  </Button>
                </div>
              }
            />
            <SettingRow
              icon={<SlidersIcon size={15} />}
              title={tr.t('dictation.permissions.accessibilityTitle')}
              description={tr.t('dictation.permissions.accessibilityDesc')}
              actions={
                <div style={{ display: 'inline-flex', gap: 6 }}>
                  <Badge tone={dict.accessibilityStatus === 'granted' ? 'healthy' : 'warning'}>
                    {dict.accessibilityStatus === 'granted' ? tr.t('common.granted') : tr.t('common.missing')}
                  </Badge>
                  <Button
                    size="sm"
                    variant="primary"
                    icon={<CheckIcon size={14} />}
                    onClick={() => {
                      void runAction((b) => b.grantPermission('accessibility'))
                        .then(() => {
                          notifyToast('toast.settingApplied');
                        })
                        .catch(handleError);
                    }}
                  >
                    {tr.t('common.grant')}
                  </Button>
                  <Button
                    size="sm"
                    icon={<RefreshIcon size={14} />}
                    onClick={() => {
                      void runAction((b) => b.repairStalePermission())
                        .then(() => {
                          notifyToast('toast.settingApplied');
                        })
                        .catch(handleError);
                    }}
                  >
                    {tr.t('dictation.permissions.repairStale')}
                  </Button>
                </div>
              }
            />
          </Card>
        </>
      )}

      {/* Ready State */}
      {activeState === 'ready' && (
        <>
          {renderMicrophoneTestCard()}

          <Card data-layer="DictationShortcutCard" data-testid="dictation-shortcut-card">
            <SectionHeader
              icon={<TerminalIcon size={16} />}
              title={tr.t('dictation.shortcut.title')}
              actions={
                <Badge tone={shortcutStatus?.active ? 'healthy' : 'warning'} data-testid="dictation-shortcut-status-badge">
                  {shortcutBadgeLabel}
                </Badge>
              }
            />
            <ShortcutRecorder
              value={dict.shortcut}
              mode={dict.shortcutMode}
              cancelKey={dict.cancelKey}
              locale={snapshot.locale}
              onChange={(shortcut) => {
                void runAction((b) => b.updateDictationConfig({ shortcut }))
                  .then(() => {
                    notifyToast('toast.settingsSaved');
                  })
                  .catch(handleError);
              }}
              onModeChange={(shortcutMode) => {
                void runAction((b) => b.updateDictationConfig({ shortcutMode }))
                  .then(() => {
                    notifyToast('toast.settingsSaved');
                  })
                  .catch(handleError);
              }}
              onCancelKeyChange={(cancelKey) => {
                void runAction((b) => b.updateDictationConfig({ cancelKey }))
                  .then(() => {
                    notifyToast('toast.settingsSaved');
                  })
                  .catch(handleError);
              }}
            />

            <SettingRow
              icon={<ChatBubbleIcon size={15} />}
              title={tr.t('dictation.shortcutTarget.label')}
              description={
                isRu
                  ? 'Выберите, отправлять ли речь в AI-чат или вставлять текст в активное поле.'
                  : 'Choose whether pressing your talk key sends speech to AI Chat or types into the focused field.'
              }
              actions={
                <SegmentedControl<VoiceShortcutTarget>
                  ariaLabel={tr.t('dictation.shortcutTarget.label')}
                  data-testid="dictation-shortcut-target-control"
                  value={dict.voiceShortcutTarget ?? 'chat'}
                  onChange={(voiceShortcutTarget) => {
                    void runAction((b) =>
                      b.updateDictationConfig({ voiceShortcutTarget }),
                    )
                      .then(() => {
                        notifyToast('toast.settingApplied');
                      })
                      .catch(handleError);
                  }}
                  options={[
                    { value: 'chat', label: tr.t('dictation.shortcutTarget.chat') },
                    { value: 'insert', label: tr.t('dictation.shortcutTarget.insert') },
                  ]}
                />
              }
            />

            <SettingRow
              icon={<TerminalIcon size={15} />}
              title={tr.t('dictation.globalShortcut')}
              description={
                shortcutStatus?.detail ||
                `${tr.t('desktopSettings.shortcut.desc')} (${shortcutBadgeLabel})`
              }
              actions={
                <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
                  {manualSnippet ? (
                    <>
                      <code className="sen-code-snippet" style={{ padding: '4px 8px' }}>
                        <bdi dir="ltr">{manualSnippet}</bdi>
                      </code>
                      <Button
                        size="sm"
                        icon={<CopyIcon size={14} />}
                        onClick={() => {
                          copyText(manualSnippet);
                        }}
                      >
                        {tr.t('common.copy')}
                      </Button>
                    </>
                  ) : null}
                  {extBridge.bindDictationShortcut ? (
                    <Button
                      size="sm"
                      variant="primary"
                      icon={<LinkIcon size={14} />}
                      data-testid="dictation-bind-shortcut-btn"
                      onClick={() => {
                        void extBridge
                          .bindDictationShortcut?.()
                          .then((st) => {
                            setShortcutStatus(st);
                            pushToast({
                              id: `bind-shortcut-${Date.now()}`,
                              text: st.detail || tr.t('dictation.shortcutUpdated'),
                              tone: 'success',
                            });
                          })
                          .catch(handleError);
                      }}
                    >
                      {tr.t('dictation.registerShortcut')}
                    </Button>
                  ) : null}
                </div>
              }
            />
          </Card>

          <Card data-layer="DictationSpeechCard" data-testid="dictation-speech-card">
            <SectionHeader
              icon={<WaveformIcon size={16} />}
              title={tr.t('dictation.speech.title')}
            />
            <SettingRow
              icon={<SparkleIcon size={15} />}
              title={tr.t('dictation.speech.engine')}
              description={
                isRu
                  ? 'Выберите способ локального распознавания речи'
                  : 'Choose how your speech is transcribed'
              }
              actions={
                <SelectMenu
                  ariaLabel={tr.t('dictation.speech.engine')}
                  value={dict.speechEngine}
                  options={engineOptions}
                  data-testid="dictation-engine-select"
                  onChange={(speechEngine) => {
                    void runAction((b) => b.updateDictationConfig({ speechEngine }))
                      .then(() => {
                        notifyToast('toast.settingsSaved');
                      })
                      .catch(handleError);
                  }}
                />
              }
            />
            <SettingRow
              icon={<SlidersIcon size={15} />}
              title={tr.t('dictation.speech.languagePreference')}
              description={tr.t('dictation.primaryLanguage')}
              actions={
                <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
                  <SelectMenu
                    ariaLabel={tr.t('dictation.speech.languagePreference')}
                    value={dict.languagePreference}
                    options={languageOptions}
                    searchable
                    data-testid="dictation-language-select"
                    onChange={(languagePreference) => {
                      void runAction((b) =>
                        b.updateDictationConfig({ languagePreference }),
                      )
                        .then(() => {
                          notifyToast('toast.settingsSaved');
                        })
                        .catch(handleError);
                    }}
                  />
                  <Button
                    size="sm"
                    onClick={() => {
                      setLangPickerOpen(true);
                    }}
                  >
                    {tr.t('common.open')}
                  </Button>
                </div>
              }
            />
            <SettingRow
              icon={<MicIcon size={15} />}
              title={tr.t('dictation.whisperModelTitle')}
              description={
                isRu
                  ? 'Все модели мультиязычные (русский + 98 языков офлайн). Модель Small заметно точнее для русского.'
                  : 'All models are multilingual (Russian + 98 languages offline). Small gives noticeably better Russian accuracy.'
              }
              actions={
                <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
                  <SelectMenu<'base' | 'small' | 'medium'>
                    ariaLabel={tr.t('dictation.whisperModelTitle')}
                    value={activeWhisperModel}
                    options={whisperModelOptions}
                    data-testid="dictation-whisper-model-select"
                    onChange={(whisperModel) => {
                      void runAction((b) =>
                        b.updateDictationConfig({ whisperModel }),
                      )
                        .then(() => {
                          notifyToast('toast.settingsSaved');
                        })
                        .catch(handleError);
                    }}
                  />
                  {isWhisperInstalled &&
                  downloadedModels.includes(activeWhisperModel) &&
                  (!appliedWhisperModel || appliedWhisperModel === activeWhisperModel) ? (
                    <Badge tone="healthy" dot data-testid="dictation-whisper-model-downloaded">
                      {tr.t('dictation.downloadedBadge')}
                    </Badge>
                  ) : isWhisperInstalled &&
                    downloadedModels.includes(activeWhisperModel) &&
                    appliedWhisperModel !== activeWhisperModel ? (
                    <Button
                      size="sm"
                      icon={<CheckIcon size={14} />}
                      data-testid="dictation-whisper-apply-model-btn"
                      onClick={() => {
                        void runAction((b) => b.installPlugin('whisper'))
                          .then(() => {
                            notifyToast('toast.settingApplied');
                          })
                          .catch(handleError);
                      }}
                    >
                      {tr.t('dictation.apply')}
                    </Button>
                  ) : (
                    <Button
                      size="sm"
                      variant="primary"
                      icon={<UpdatesDownloadIcon size={14} />}
                      disabled={whisperInstalling}
                      data-testid="dictation-whisper-apply-model-btn"
                      onClick={() => {
                        void runAction((b) => b.installPlugin('whisper'))
                          .then(() => {
                            notifyToast('toast.pluginInstallStarted');
                          })
                          .catch(handleError);
                      }}
                    >
                      {tr.t('dictation.downloadAndApply')}
                    </Button>
                  )}
                </div>
              }
            />
            <div className="sen-whisper-packs-block" data-testid="dictation-whisper-lang-packs">
              <div className="sen-whisper-packs-header">
                <span className="sen-whisper-packs-title">{tr.t('dictation.langPacksTitle')}</span>
                <span className="sen-whisper-packs-hint">
                  {isRu
                    ? 'Выберите активные языки (Русский включён офлайн; выбор только Русского строго фиксирует распознавание на русском).'
                    : 'Pick active languages (Русский is included offline; selecting only Русский locks recognition strictly to Russian).'}
                </span>
              </div>
              <div className="sen-whisper-packs-grid" role="group" aria-label={tr.t('dictation.langPacksTitle')}>
                {whisperLanguagePackCatalog.map((lang) => {
                  const selected = activeWhisperPacks.includes(lang.code);
                  return (
                    <button
                      key={lang.code}
                      type="button"
                      className={`sen-whisper-pack-chip ${selected ? 'is-selected' : ''}`.trim()}
                      data-testid={`whisper-lang-pack-${lang.code}`}
                      aria-pressed={selected}
                      onClick={() => {
                        handleToggleWhisperLangPack(lang.code);
                      }}
                    >
                      {selected ? <CheckIcon size={12} /> : null}
                      <span>{lang.label}</span>
                      <span className="sen-whisper-pack-tag">{lang.tag}</span>
                    </button>
                  );
                })}
              </div>
            </div>
            <div className="sen-addon-row-wrap" data-testid="dictation-whisper-row">
              <SettingRow
                icon={<MicIcon size={15} />}
                title={tr.t('dictation.speech.engineWhisper')}
                description={tr.t('plugins.desc.whisper')}
                actions={
                  whisperInstalling && snapshot.plugins.activeInstall ? (
                    <Badge tone="primary" mono data-testid="dictation-whisper-downloading">
                      {isRu
                        ? `Скачивание ${Math.round(snapshot.plugins.activeInstall.progressPercent)}%`
                        : `Downloading ${Math.round(snapshot.plugins.activeInstall.progressPercent)}%`}
                    </Badge>
                  ) : isWhisperInstalled ? (
                    <Badge tone="healthy" dot data-testid="dictation-whisper-installed">
                      {tr.t('dictation.downloadedBadge')}
                    </Badge>
                  ) : whisperError ? (
                    <Badge tone="destructive" data-testid="dictation-whisper-failed-badge">
                      {isRu ? 'Не скачалось' : 'Download failed'}
                    </Badge>
                  ) : (
                    <Button
                      size="sm"
                      variant="primary"
                      icon={<UpdatesDownloadIcon size={14} />}
                      onClick={() => {
                        void runAction((b) => b.installPlugin('whisper'))
                          .then(() => {
                            notifyToast('toast.pluginInstallStarted');
                          })
                          .catch(handleError);
                      }}
                    >
                      {tr.t('common.install')}
                    </Button>
                  )
                }
              />
              {whisperInstalling && snapshot.plugins.activeInstall ? (
                <Meter
                  value={Math.round(snapshot.plugins.activeInstall.progressPercent)}
                  max={100}
                  label={`${snapshot.plugins.activeInstall.stageName} (${snapshot.plugins.activeInstall.stageIndex}/${snapshot.plugins.activeInstall.stageTotal})`}
                  detail={`${Math.round(snapshot.plugins.activeInstall.progressPercent)}%`}
                />
              ) : null}
              {whisperError ? (
                <DownloadErrorBanner
                  compact
                  component="whisper"
                  rawError={whisperError}
                  attemptCount={whisperAddon?.failureAttempts}
                  locale={snapshot.locale}
                  testId="dictation-whisper-error-banner"
                  retryTestId="dictation-whisper-retry-btn"
                  onRetry={() => {
                    void runAction((b) => b.retryFailedPlugin('whisper'))
                      .then(() => {
                        notifyToast('toast.pluginInstallStarted');
                      })
                      .catch(handleError);
                  }}
                />
              ) : null}
            </div>
          </Card>

          {/* Floating Indicator Card (Urgent #11 & #19: interactive 9-zone monitor picker) */}
          <Card data-layer="DictationFloatingIndicatorCard" data-testid="dictation-floating-indicator-card">
            <SectionHeader
              icon={<WaveformIcon size={16} />}
              title={tr.t('dictation.floatingIndicator')}
              subtitle={tr.t('dictation.hudSettings.placement')}
            />
            <HudPositionPicker
              value={activeHudSnapPosition}
              locale={snapshot.locale}
              onChange={handleSelectHudSnap}
              onPreview={handlePreviewHud}
            />
          </Card>

        </>
      )}

      {/* Mode Variants State */}
      {activeState === 'mode-variants' && (
        <Card data-testid="dictation-mode-variants-card">
          <SectionHeader
            icon={<SlidersIcon size={16} />}
            title={tr.t('dictation.shortcutBehavior')}
          />
          <SettingRow
            title={tr.t('dictation.mode.modifierSide')}
            actions={
              <SegmentedControl<ModifierSide>
                ariaLabel={tr.t('dictation.mode.modifierSide')}
                value={dict.shortcut.side}
                onChange={(side) => {
                  void runAction((b) =>
                    b.updateDictationConfig({ shortcut: { ...dict.shortcut, side } }),
                  )
                    .then(() => {
                      notifyToast('toast.settingsSaved');
                    })
                    .catch(handleError);
                }}
                options={[
                  { value: 'Left', label: tr.t('dictation.mode.sideLeft') },
                  { value: 'Either', label: tr.t('dictation.mode.sideEither') },
                  { value: 'Right', label: tr.t('dictation.mode.sideRight') },
                ]}
              />
            }
          />
          <SettingRow
            title={tr.t('dictation.shortcut.activationMode')}
            description={tr.t('dictation.shortcut.activationDesc')}
            actions={
              <SegmentedControl<ShortcutMode>
                ariaLabel={tr.t('dictation.shortcut.activationMode')}
                value={dict.shortcutMode}
                onChange={(shortcutMode) => {
                  void runAction((b) => b.updateDictationConfig({ shortcutMode }))
                    .then(() => {
                      notifyToast('toast.settingsSaved');
                    })
                    .catch(handleError);
                }}
                options={[
                  { value: 'HoldOrDoubleTap', label: tr.t('dictation.mode.holdOrDoubleTap') },
                  { value: 'Hold', label: tr.t('dictation.mode.hold') },
                  { value: 'Tap', label: tr.t('dictation.mode.tap') },
                  { value: 'DoubleTap', label: tr.t('dictation.mode.doubleTap') },
                ]}
              />
            }
          />
          <SettingRow
            title={tr.t('dictation.mode.tapOrHold')}
            description={tr.t('dictation.mode.tapOrHoldDesc')}
            actions={
              <Switch
                checked={dict.tapOrHoldEnabled}
                label={tr.t('dictation.mode.tapOrHold')}
                onChange={(tapOrHoldEnabled) => {
                  void runAction((b) => b.updateDictationConfig({ tapOrHoldEnabled }))
                    .then(() => {
                      notifyToast('toast.settingsSaved');
                    })
                    .catch(handleError);
                }}
              />
            }
          />
          <SettingRow
            title={tr.t('dictation.cancelKey')}
            description={tr.t('dictation.mode.cancelShortcutDesc')}
            actions={
              <div style={{ display: 'inline-flex', alignItems: 'center', gap: 8 }}>
                <Keycap>{dict.cancelKey}</Keycap>
                <Button
                  size="sm"
                  onClick={() => {
                    void runAction((b) => b.updateDictationConfig({ cancelKey: 'Escape' }))
                      .then(() => {
                        notifyToast('toast.settingApplied');
                      })
                      .catch(handleError);
                  }}
                >
                  {tr.t('dictation.mode.restoreDefault')}
                </Button>
              </div>
            }
          />
        </Card>
      )}

      {/* Mic & Additional Options Expanded State */}
      {showOptionsExpanded && (
        <Card data-layer="AdditionalOptionsDisclosure" data-testid="dictation-options-expanded-card">
          <SectionHeader
            icon={<SlidersIcon size={16} />}
            title={tr.t('dictation.options.title')}
            actions={
              <Button
                size="sm"
                onClick={() => {
                  void runAction((b) => b.setScreenState('screen-dictation', 'ready')).catch(
                    handleError,
                  );
                }}
              >
                {tr.t('common.collapse')}
              </Button>
            }
          />

          <h4 className="sen-subsection-label">{tr.t('dictation.options.micSection')}</h4>
          <SettingRow
            id="target-mic-row"
            highlighted
            icon={<MicIcon size={15} />}
            title={tr.t('dictation.options.inputDevice')}
            description={tr.t('dictation.systemDefaultMicHint')}
            actions={
              <SelectMenu
                ariaLabel={tr.t('dictation.options.inputDevice')}
                value={dict.inputDeviceId}
                options={micDeviceOptions}
                data-testid="dictation-mic-device-select"
                onChange={(inputDeviceId) => {
                  void runAction((b) => b.updateDictationConfig({ inputDeviceId }))
                    .then(() => {
                      notifyToast('toast.settingsSaved');
                    })
                    .catch(handleError);
                }}
              />
            }
          />
          <SettingRow
            title={tr.t('dictation.options.avoidBluetooth')}
            description={tr.t('dictation.options.avoidBluetoothDesc')}
            actions={
              <Switch
                checked={dict.avoidBluetoothMic}
                label={tr.t('dictation.options.avoidBluetooth')}
                onChange={(avoidBluetoothMic) => {
                  void runAction((b) => b.updateDictationConfig({ avoidBluetoothMic }))
                    .then(() => {
                      notifyToast('toast.settingsSaved');
                    })
                    .catch(handleError);
                }}
              />
            }
          />
          <SettingRow
            title={tr.t('dictation.options.micActivation')}
            actions={
              <SegmentedControl<'cold' | 'warm'>
                ariaLabel={tr.t('dictation.options.micActivation')}
                value={dict.micWarmMode}
                onChange={(micWarmMode) => {
                  void runAction((b) => b.updateDictationConfig({ micWarmMode }))
                    .then(() => {
                      notifyToast('toast.settingsSaved');
                    })
                    .catch(handleError);
                }}
                options={[
                  { value: 'cold', label: tr.t('dictation.options.micCold') },
                  { value: 'warm', label: tr.t('dictation.options.micWarm') },
                ]}
              />
            }
          />

          <h4 className="sen-subsection-label">{tr.t('dictation.options.feedbackSection')}</h4>
          <SettingRow
            title={tr.t('dictation.soundEffects')}
            description={
              isRu
                ? 'Звуки Tactile Wood для диктовки, ответов ИИ и подтверждений'
                : 'Tactile Wood sounds for dictation, AI replies, and approvals'
            }
            actions={
              <Switch
                checked={dict.soundEffectsEnabled}
                label={tr.t('dictation.soundEffects')}
                onChange={(soundEffectsEnabled) => {
                  void runAction((b) => b.updateDictationConfig({ soundEffectsEnabled }))
                    .then(() => {
                      notifyToast('toast.settingsSaved');
                    })
                    .catch(handleError);
                }}
              />
            }
          />
          <SettingRow
            title={tr.t('dictation.options.soundVolume')}
            actions={
              <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                <Slider
                  value={dict.soundVolume}
                  min={0}
                  max={100}
                  ariaLabel={tr.t('dictation.options.soundVolume')}
                  onChange={(soundVolume) => {
                    void runAction((b) => b.updateDictationConfig({ soundVolume })).catch(handleError);
                  }}
                />
                <Button
                  variant="secondary"
                  size="sm"
                  data-testid="dictation-test-sound-btn"
                  disabled={!dict.soundEffectsEnabled || dict.soundVolume <= 0}
                  onClick={() => {
                    void bridge.playSoundCue?.('done')?.catch(() => undefined);
                  }}
                >
                  {isRu ? 'Проверить' : 'Test'}
                </Button>
              </div>
            }
          />
          <SettingRow
            title={tr.t('dictation.options.muteOutput')}
            description={tr.t('dictation.muteOtherAudioHint')}
            actions={
              <Switch
                checked={dict.muteOtherAudio}
                label={tr.t('dictation.options.muteOutput')}
                onChange={(muteOtherAudio) => {
                  void runAction((b) => b.updateDictationConfig({ muteOtherAudio }))
                    .then(() => {
                      notifyToast('toast.settingsSaved');
                    })
                    .catch(handleError);
                }}
              />
            }
          />

          <h4 className="sen-subsection-label">{tr.t('dictation.options.pastingSection')}</h4>
          <SettingRow
            icon={<SparkleIcon size={15} />}
            title={tr.t('dictation.aiCleanup')}
            description={tr.t('dictation.cleanup.desc')}
            actions={
              <Switch
                checked={dict.aiCleanupEnabled}
                label={tr.t('dictation.aiCleanup')}
                data-testid="dictation-ai-cleanup-switch"
                onChange={(aiCleanupEnabled) => {
                  void runAction((b) => b.updateDictationConfig({ aiCleanupEnabled }))
                    .then(() => {
                      notifyToast('toast.settingsSaved');
                    })
                    .catch(handleError);
                }}
              />
            }
          />
          <SettingRow
            title={tr.t('dictation.liveTyping')}
            description={
              dict.aiCleanupEnabled
                ? tr.t('dictation.liveTypingDisabledHint')
                : tr.t('dictation.liveTypingHint')
            }
            actions={
              <Switch
                checked={dict.liveTypingEnabled}
                label={tr.t('dictation.liveTyping')}
                disabled={dict.copyOnlyMode || dict.aiCleanupEnabled}
                onChange={(liveTypingEnabled) => {
                  void runAction((b) => b.updateDictationConfig({ liveTypingEnabled }))
                    .then(() => {
                      notifyToast('toast.settingsSaved');
                    })
                    .catch(handleError);
                }}
              />
            }
          />
          <SettingRow
            title={tr.t('dictation.options.restoreClipboard')}
            description={tr.t('dictation.options.restoreClipboardDesc')}
            actions={
              <Switch
                checked={dict.restoreClipboard}
                label={tr.t('dictation.options.restoreClipboard')}
                onChange={(restoreClipboard) => {
                  void runAction((b) => b.updateDictationConfig({ restoreClipboard }))
                    .then(() => {
                      notifyToast('toast.settingsSaved');
                    })
                    .catch(handleError);
                }}
              />
            }
          />
          <SettingRow
            title={tr.t('dictation.copyOnlyMode')}
            actions={
              <Switch
                checked={dict.copyOnlyMode}
                label={tr.t('dictation.copyOnlyMode')}
                onChange={(copyOnlyMode) => {
                  void runAction((b) => b.updateDictationConfig({ copyOnlyMode }))
                    .then(() => {
                      notifyToast('toast.settingsSaved');
                    })
                    .catch(handleError);
                }}
              />
            }
          />
        </Card>
      )}

      {/* Cleanup Policy State */}
      {activeState === 'cleanup-policy' && (
        <Card data-layer="DictationCleanupPolicyCard" data-testid="dictation-cleanup-policy-card">
          <SectionHeader
            icon={<SparkleIcon size={16} />}
            title={tr.t('dictation.aiCleanupPolicy')}
            subtitle={tr.t('dictation.cleanup.desc')}
          />
          <SettingRow
            icon={<SparkleIcon size={15} />}
            title={tr.t('dictation.aiCleanup')}
            description={tr.t('dictation.cleanup.desc')}
            actions={
              <Switch
                checked={dict.aiCleanupEnabled}
                label={tr.t('dictation.aiCleanup')}
                data-testid="dictation-ai-cleanup-switch"
                onChange={(aiCleanupEnabled) => {
                  void runAction((b) => b.updateDictationConfig({ aiCleanupEnabled }))
                    .then(() => {
                      notifyToast('toast.settingsSaved');
                    })
                    .catch(handleError);
                }}
              />
            }
          />
          <SettingRow
            title={tr.t('dictation.liveTyping')}
            description={
              dict.aiCleanupEnabled
                ? tr.t('dictation.liveTypingDisabledHint')
                : tr.t('dictation.liveTypingHint')
            }
            actions={
              <Switch
                checked={dict.liveTypingEnabled}
                label={tr.t('dictation.liveTyping')}
                disabled={dict.copyOnlyMode || dict.aiCleanupEnabled}
                onChange={(liveTypingEnabled) => {
                  void runAction((b) => b.updateDictationConfig({ liveTypingEnabled }))
                    .then(() => {
                      notifyToast('toast.settingsSaved');
                    })
                    .catch(handleError);
                }}
              />
            }
          />
        </Card>
      )}

      {/* Diagnostics Lab State */}
      {activeState === 'diagnostics-lab' && (
        <div className="sen-screen-stack">
          <Card variant="alert" data-testid="dictation-listener-interrupted-card">
            <SectionHeader
              icon={<WarningTriangleIcon size={16} />}
              title={tr.t('dictation.diag.listenerInterrupted')}
              subtitle={tr.t('dictation.hotkeyAttention')}
              actions={
                <Button
                  size="sm"
                  variant="primary"
                  icon={<RefreshIcon size={14} />}
                  onClick={() => {
                    void runAction((b) => b.repairStalePermission())
                      .then(() => {
                        notifyToast('toast.settingApplied');
                      })
                      .catch(handleError);
                  }}
                >
                  {tr.t('dictation.diag.reopenListener')}
                </Button>
              }
            />
          </Card>

          <Card data-layer="DebugHudLab" data-testid="dictation-debug-hud-lab">
            <SectionHeader
              icon={<TerminalIcon size={16} />}
              title={tr.t('dictation.diag.labTitle')}
            />
            <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8 }}>
              <Button
                size="sm"
                icon={<PlayIcon size={14} />}
                onClick={() => {
                  void runAction((b) => b.triggerDictationTest('listening')).catch(handleError);
                }}
              >
                {tr.t('hud.state.listening')}
              </Button>
              <Button
                size="sm"
                icon={<PlayIcon size={14} />}
                onClick={() => {
                  void runAction((b) => b.triggerDictationTest('transcribing')).catch(handleError);
                }}
              >
                {tr.t('hud.state.transcribing')}
              </Button>
              <Button
                size="sm"
                icon={<PlayIcon size={14} />}
                onClick={() => {
                  void runAction((b) => b.triggerDictationTest('cleanup')).catch(handleError);
                }}
              >
                {tr.t('hud.state.cleanup')}
              </Button>
              <Button
                size="sm"
                icon={<PlayIcon size={14} />}
                onClick={() => {
                  void runAction((b) => b.triggerDictationTest('insertion')).catch(handleError);
                }}
              >
                {tr.t('hud.state.insertion')}
              </Button>
              <Button
                size="sm"
                icon={<PlayIcon size={14} />}
                onClick={() => {
                  void runAction((b) => b.triggerDictationTest('error-silence')).catch(handleError);
                }}
              >
                {tr.t('hud.state.errorSilence')}
              </Button>
            </div>
            <SettingRow
              icon={<CopyIcon size={15} />}
              title={isRu ? 'JSON состояния диктовки' : 'Dictation state JSON'}
              description={
                isRu
                  ? 'Скопировать диагностику диктовки в буфер обмена'
                  : 'Copy current dictation diagnostics to clipboard'
              }
              actions={
                <div style={{ display: 'inline-flex', gap: 6 }}>
                  <Button
                    size="sm"
                    icon={<CopyIcon size={14} />}
                    onClick={() => {
                      copyText(JSON.stringify(dict, null, 2), tr.t('common.copied'));
                    }}
                  >
                    {tr.t('common.copy')} JSON
                  </Button>
                  <Button
                    size="sm"
                    onClick={() => {
                      void runAction((b) => b.triggerDictationTest('hidden-armed')).catch(handleError);
                    }}
                  >
                    {tr.t('common.clear')}
                  </Button>
                </div>
              }
            />
          </Card>
        </div>
      )}

      <SearchablePicker
        open={langPickerOpen}
        title={tr.t('dictation.speech.languagePreference')}
        selectedId={dict.languagePreference}
        items={languageOptions.map((l) => ({
          id: l.value,
          label: l.label,
          keywords: `${l.value} ${l.detail}`,
          badge: l.value,
        }))}
        onSelect={(code) => {
          void runAction((b) => b.updateDictationConfig({ languagePreference: code }))
            .then(() => {
              notifyToast('toast.settingsSaved');
            })
            .catch(handleError);
        }}
        onClose={() => {
          setLangPickerOpen(false);
        }}
      />

      <ModalSheet
        open={setupGuideOpen}
        title={tr.t('dictation.setupGuideBtn')}
        maxWidthPx={620}
        data-testid="dictation-setup-guide-modal"
        onClose={closeSetupGuide}
      >
        <DictationOnboardingWizard
          inModal
          step={guideStep}
          locale={snapshot.locale}
          interactiveFlow
          autoAdvanceOnPermissions={false}
          microphoneStatus={dict.microphoneStatus}
          accessibilityStatus={
            guideStep === 'revoked-mid-use' ? 'stale' : dict.accessibilityStatus
          }
          speechPermissionStatus={dict.speechPermissionStatus}
          selectedEngine={dict.speechEngine}
          selectedLanguage={dict.languagePreference}
          whisperInstalled={isWhisperInstalled}
          whisperError={whisperError}
          whisperFailureAttempts={whisperAddon?.failureAttempts ?? 0}
          whisperInstalling={whisperInstalling}
          modelDownloadProgress={
            whisperInstalling && snapshot.plugins.activeInstall
              ? snapshot.plugins.activeInstall.progressPercent
              : null
          }
          onRetryWhisper={() => {
            void runAction((b) => b.retryFailedPlugin('whisper')).catch(handleError);
          }}
          vmReady={snapshot.vm.phase === 'Ready'}
          vmPhase={snapshot.vm.phase}
          activeProviderLabel={activeProviderLabel}
          shortcut={dict.shortcut}
          shortcutMode={dict.shortcutMode}
          cancelKey={dict.cancelKey}
          practiceHint={dict.practiceHint}
          practiceTranscript={guideLiveTranscript ?? dict.practiceTranscript}
          audioDevices={devices}
          selectedInputDeviceId={dict.inputDeviceId}
          liveRecording={guideLiveRecording}
          liveRmsLevel={guideLiveRmsLevel}
          livePeakLevel={guideLivePeakLevel}
          liveStatusMessage={guideLiveStatusMessage}
          micTestActive={setupGuideOpen && (guideStep === 'step1' || guideStep === 'step4')}
          shortcutStatus={shortcutStatus}
          subscribeMicLevel={subscribeMicLevel}
          onStepChange={(step) => {
            setGuideStep(step);
          }}
          onSelectInputDevice={(inputDeviceId) => {
            void runAction((b) => b.updateDictationConfig({ inputDeviceId })).catch(handleError);
          }}
          onRefreshAudioDevices={refreshDevices}
          onBindShortcut={() => {
            if (!extBridge.bindDictationShortcut) return;
            void extBridge
              .bindDictationShortcut()
              .then((st) => {
                setShortcutStatus(st);
                pushToast({
                  id: `bind-ok-${Date.now()}`,
                  text: st.detail || tr.t('dictation.shortcutUpdated'),
                  tone: 'success',
                });
              })
              .catch(handleError);
          }}
          onCopyManualSnippet={(snippet) => {
            copyText(snippet);
          }}
          onStartVmAndWhisper={() => {
            void runAction(async (b) => {
              if (snapshot.vm.phase === 'NotProvisioned') {
                await b.startProvisioning();
              } else if (snapshot.vm.phase !== 'Ready') {
                await b.startVm();
              }
              if (!isWhisperInstalled) {
                return b.installPlugin('whisper');
              }
              return b.getSnapshot();
            }).catch(handleError);
          }}
          onOpenModelSettings={() => {
            closeSetupGuide();
            void runAction((b) => b.navigate('screen-model')).catch(handleError);
          }}
          onStartLiveMic={() => {
            setGuideLiveStatusMessage(null);
            setGuideLiveRecording(true);
            const liveBridge = extBridge as typeof extBridge & {
              startLiveDictation?: (
                deviceUid?: string | null,
                insertText?: boolean,
                suppressHud?: boolean,
              ) => Promise<unknown>;
            };
            if (liveBridge.startLiveDictation) {
              void liveBridge.startLiveDictation(dict.inputDeviceId, false, true).catch((err: unknown) => {
                setGuideLiveRecording(false);
                handleError(err);
              });
            }
          }}
          onStopLiveMic={() => {
            setGuideLiveRecording(false);
            if (!extBridge.stopLiveDictation) return;
            void extBridge
              .stopLiveDictation(false)
              .then((res) => {
                if (res.ok && res.transcript) {
                  setGuideLiveTranscript(res.transcript);
                  setGuideLiveStatusMessage(res.statusMessage || tr.t('dictation.transcriptionComplete'));
                } else {
                  setGuideLiveStatusMessage(
                    res.statusMessage || tr.t('dictation.live.noVmWhisperNotice'),
                  );
                }
              })
              .catch(handleError);
          }}
          onGrantMicrophone={() => {
            void runAction((b) => b.grantPermission('microphone')).catch(handleError);
          }}
          onGrantAccessibility={() => {
            void runAction((b) => b.grantPermission('accessibility')).catch(handleError);
          }}
          onOpenOsSettings={(target) => {
            void runAction((b) => b.grantPermission(target)).catch(handleError);
          }}
          onRepairStalePermission={() => {
            void runAction(async (b) => {
              await b.repairStalePermission();
              setGuideStep('step2');
              return b.getSnapshot();
            }).catch(handleError);
          }}
          onSelectEngine={(speechEngine) => {
            void runAction((b) => b.updateDictationConfig({ speechEngine })).catch(handleError);
          }}
          onSelectLanguage={(languagePreference) => {
            void runAction((b) => b.updateDictationConfig({ languagePreference })).catch(handleError);
          }}
          onInstallWhisper={() => {
            void runAction(async (b) => {
              const updated = await b.installPlugin('whisper');
              const updatedWhisper = updated.plugins.vmAddons.find((a) => a.id === 'whisper');
              const installed = isComponentStrictlyInstalled(
                updatedWhisper,
                updated.dictation.whisperInstalled,
              );
              if (installed) {
                return b.updateDictationConfig({ whisperInstalled: true });
              }
              return updated;
            }).catch(handleError);
          }}
          onShortcutChange={(shortcut) => {
            void runAction((b) => b.updateDictationConfig({ shortcut })).catch(handleError);
          }}
          onShortcutModeChange={(shortcutMode) => {
            void runAction((b) => b.updateDictationConfig({ shortcutMode })).catch(handleError);
          }}
          onCancelKeyChange={(cancelKey) => {
            void runAction((b) => b.updateDictationConfig({ cancelKey })).catch(handleError);
          }}
          onPracticeTrigger={() => {
            void runAction((b) =>
              b.updateDictationConfig({
                practiceHint: 'success',
                practiceTranscript: 'Hello, this is a live Dictator dictation test.',
              }),
            ).catch(handleError);
          }}
          onDismiss={closeSetupGuide}
          onFinish={() => {
            void runAction(async (b) => {
              await b.advanceOnboarding('step5');
              return b.updateDictationConfig({ enabled: true });
            })
              .then(() => {
                closeSetupGuide();
              })
              .catch(handleError);
          }}
        />
      </ModalSheet>
    </div>
  );
}
