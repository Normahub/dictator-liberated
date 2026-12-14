import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { createTranslator, getDirection, type Translator } from '@dictator-liberated/i18n';
import {
  SCREEN_STATE_INVENTORY,
  useBridge,
  type AudioInputDeviceInfo,
  type DictationShortcutStatus,
  type MicLevelSample,
  type OnboardingStateId,
} from '../../bridge';
import {
  DictationOnboardingWizard,
  PermissionGuideOverlay,
} from '../../components/onboarding';
import {
  Badge,
  Button,
  MicIcon,
  SegmentedControl,
} from '../../components/ui';
import '../s01_s08_styles.css';
import { isComponentStrictlyInstalled } from '../../utils/downloadErrors';

function resolveOnboardingStateLabel(state: OnboardingStateId, tr: Translator): string {
  switch (state) {
    case 'step1':
      return tr.t('onboarding.stepBadge', { current: 1, total: 5 });
    case 'step2':
      return tr.t('onboarding.stepBadge', { current: 2, total: 5 });
    case 'step3':
      return tr.t('onboarding.stepBadge', { current: 3, total: 5 });
    case 'step4':
      return tr.t('onboarding.stepBadge', { current: 4, total: 5 });
    case 'step5':
      return tr.t('onboarding.stepBadge', { current: 5, total: 5 });
    case 'revoked-mid-use':
      return tr.t('dictation.wizard.permissionRepair');
  }
}

export interface DictationOnboardingScreenProps {
  readonly debugStates?: boolean;
}

export function DictationOnboardingScreen({ debugStates }: DictationOnboardingScreenProps = {}) {
  const { bridge, snapshot, runAction, pushToast } = useBridge();
  const extBridge = bridge;
  const tr = useMemo(() => createTranslator(snapshot.locale), [snapshot.locale]);
  const dir = getDirection(snapshot.locale);
  const showDebugBar =
    debugStates ??
    (import.meta.env.DEV &&
      typeof window !== 'undefined' &&
      new URLSearchParams(window.location.search).get('debug') === '1');

  const activeState = snapshot.activeStates['screen-onboarding'];
  const dict = snapshot.dictation;
  const [standaloneGuideOpen, setStandaloneGuideOpen] = useState(false);
  const [audioDevices, setAudioDevices] = useState<readonly AudioInputDeviceInfo[]>([]);
  const [shortcutStatus, setShortcutStatus] = useState<DictationShortcutStatus | null>(null);
  const [liveRecording, setLiveRecording] = useState(false);
  const [liveRmsLevel, setLiveRmsLevel] = useState(0);
  const [livePeakLevel, setLivePeakLevel] = useState(0);
  const [liveStatusMessage, setLiveStatusMessage] = useState<string | null>(null);
  const [liveTranscript, setLiveTranscript] = useState<string | undefined>(undefined);

  const handleError = useCallback(
    (err: unknown) => {
      pushToast({
        id: `onboarding-err-${Date.now()}`,
        text: err instanceof Error ? err.message : String(err),
        tone: 'error',
      });
    },
    [pushToast],
  );

  const loadAudioDevices = useCallback(() => {
    if (!extBridge.listAudioDevices) return;
    void extBridge
      .listAudioDevices()
      .then((devs) => {
        setAudioDevices(devs);
      })
      .catch(() => undefined);
  }, [extBridge]);

  useEffect(() => {
    loadAudioDevices();
    if (extBridge.getDictationShortcutStatus) {
      void extBridge
        .getDictationShortcutStatus()
        .then((st) => {
          setShortcutStatus(st);
        })
        .catch(() => undefined);
    }
  }, [extBridge, loadAudioDevices]);

  // Auto-run PipeWire mic monitor on Step 1 & Step 4; stop cleanly on exit/unmount
  useEffect(() => {
    const shouldMonitor = activeState === 'step1' || activeState === 'step4';
    if (!shouldMonitor) {
      return undefined;
    }
    let cancelled = false;
    if (extBridge.startMicMonitor) {
      void extBridge.startMicMonitor(dict.inputDeviceId).catch(() => undefined);
    }
    const unsub = extBridge.onMicLevel?.((sample) => {
      if (!cancelled) {
        setLiveRmsLevel(sample.level);
        setLivePeakLevel(sample.peak);
      }
    });
    return () => {
      cancelled = true;
      unsub?.();
      if (extBridge.stopMicMonitor) {
        void extBridge.stopMicMonitor().catch(() => undefined);
      }
    };
  }, [activeState, dict.inputDeviceId, extBridge]);

  const subscribeMicLevel = useCallback(
    (handler: (sample: MicLevelSample) => void) => {
      if (!extBridge.onMicLevel) {
        return () => undefined;
      }
      return extBridge.onMicLevel(handler);
    },
    [extBridge],
  );

  const liveRecordingRef = useRef(liveRecording);
  liveRecordingRef.current = liveRecording;
  useEffect(() => {
    return () => {
      if (liveRecordingRef.current && extBridge.stopLiveDictation) {
        void extBridge.stopLiveDictation(false).catch(() => undefined);
      }
    };
  }, [extBridge]);

  const activeProviderLabel = useMemo(() => {
    const active = snapshot.models.accounts.find((a) => a.active || a.connected);
    return active?.displayName ?? null;
  }, [snapshot.models.accounts]);

  const whisperAddon = snapshot.plugins.vmAddons.find((a) => a.id === 'whisper');
  const isWhisperInstalled = isComponentStrictlyInstalled(whisperAddon, dict.whisperInstalled);
  const whisperInstalling = snapshot.plugins.activeInstall?.addonId === 'whisper';
  const whisperError =
    !isWhisperInstalled && !whisperInstalling ? (whisperAddon?.backoffNote ?? null) : null;

  return (
    <div
      className="sen-screen-root"
      data-layer="Screen_DictationOnboarding"
      data-state={activeState}
      data-testid="screen-onboarding"
      dir={dir}
      lang={snapshot.locale}
    >
      {showDebugBar ? (
        <div className="sen-screen-statebar">
          <span className="sen-screen-statebar-title">
            <MicIcon size={15} />
            <span>{tr.t('nav.screen.onboarding')}</span>
            <Badge mono>{activeState}</Badge>
          </span>
          <div style={{ display: 'inline-flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
            <SegmentedControl
              ariaLabel={tr.t('nav.screen.onboarding')}
              value={activeState}
              data-testid="onboarding-state-switcher"
              onChange={(next) => {
                void runAction((b) => b.advanceOnboarding(next)).catch(handleError);
              }}
              options={SCREEN_STATE_INVENTORY['screen-onboarding'].map((s) => ({
                value: s,
                label: resolveOnboardingStateLabel(s, tr),
              }))}
            />
            <Button
              size="sm"
              onClick={() => {
                setStandaloneGuideOpen((v) => !v);
              }}
            >
              {tr.t('onboarding.guide.title')}
            </Button>
          </div>
        </div>
      ) : null}

      <DictationOnboardingWizard
        step={activeState}
        locale={snapshot.locale}
        interactiveFlow
        autoAdvanceOnPermissions={false}
        microphoneStatus={dict.microphoneStatus}
        accessibilityStatus={
          activeState === 'revoked-mid-use' ? 'stale' : dict.accessibilityStatus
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
        practiceTranscript={liveTranscript ?? dict.practiceTranscript}
        audioDevices={audioDevices}
        selectedInputDeviceId={dict.inputDeviceId}
        liveRecording={liveRecording}
        liveRmsLevel={liveRmsLevel}
        livePeakLevel={livePeakLevel}
        liveStatusMessage={liveStatusMessage}
        micTestActive={activeState === 'step1' || activeState === 'step4'}
        shortcutStatus={shortcutStatus}
        subscribeMicLevel={subscribeMicLevel}
        onSelectInputDevice={(inputDeviceId) => {
          void runAction((b) => b.updateDictationConfig({ inputDeviceId })).catch(handleError);
        }}
        onRefreshAudioDevices={loadAudioDevices}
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
          const clip = typeof navigator !== 'undefined' ? navigator.clipboard : undefined;
          if (clip) {
            void clip.writeText(snippet).catch(() => undefined);
          }
          pushToast({
            id: `copy-shortcut-${Date.now()}`,
            text: tr.t('common.copied'),
            tone: 'success',
          });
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
          void runAction((b) => b.navigate('screen-model')).catch(handleError);
        }}
        onStartLiveMic={() => {
          setLiveStatusMessage(null);
          setLiveRecording(true);
          const liveBridge = extBridge as typeof extBridge & {
            startLiveDictation?: (
              deviceUid?: string | null,
              insertText?: boolean,
              suppressHud?: boolean,
            ) => Promise<unknown>;
          };
          if (liveBridge.startLiveDictation) {
            void liveBridge.startLiveDictation(dict.inputDeviceId, false, true).catch((err: unknown) => {
              setLiveRecording(false);
              handleError(err);
            });
          }
        }}
        onStopLiveMic={() => {
          setLiveRecording(false);
          if (!extBridge.stopLiveDictation) return;
          void extBridge
            .stopLiveDictation(false)
            .then((res) => {
              if (res.ok && res.transcript) {
                setLiveTranscript(res.transcript);
                setLiveStatusMessage(res.statusMessage || tr.t('dictation.transcriptionComplete'));
              } else {
                setLiveStatusMessage(
                  res.statusMessage || tr.t('dictation.live.noVmWhisperNotice'),
                );
              }
            })
            .catch(handleError);
        }}
        onStepChange={(step) => {
          void runAction((b) => b.advanceOnboarding(step)).catch(handleError);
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
            return b.advanceOnboarding('step2');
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
        onDismiss={() => {
          void runAction((b) => b.navigate('screen-dictation', 'ready')).catch(handleError);
        }}
        onFinish={() => {
          void runAction(async (b) => {
            await b.advanceOnboarding('step5');
            await b.updateDictationConfig({ enabled: true });
            return b.navigate('screen-dictation', 'ready');
          }).catch(handleError);
        }}
      />

      {standaloneGuideOpen ? (
        <PermissionGuideOverlay
          visible
          locale={snapshot.locale}
          targetPermission="accessibility"
          granted={dict.accessibilityStatus === 'granted'}
          onOpenOsSettings={(target) => {
            void runAction((b) => b.grantPermission(target)).catch(handleError);
          }}
          onClose={() => {
            setStandaloneGuideOpen(false);
          }}
        />
      ) : null}
    </div>
  );
}
