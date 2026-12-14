import { useEffect, useMemo, useState } from 'react';
import { createTranslator, getDirection, type Translator } from '@dictator-liberated/i18n';
import { isWindowBackgrounded } from '../../utils/windowVisibility';
import {
  SCREEN_STATE_INVENTORY,
  useBridge,
  type HudStateId,
} from '../../bridge';
import {
  FloatingDictationHud,
  type HudNoticeKind,
  type HudPosition,
} from '../../components/hud';
import {
  Badge,
  Button,
  Card,
  CheckCircleIcon,
  MicIcon,
  SectionHeader,
  SegmentedControl,
  SettingRow,
  SlidersIcon,
  Slider,
  SparkleIcon,
  Switch,
  WarningTriangleIcon,
  WaveformIcon,
} from '../../components/ui';
import '../s01_s08_styles.css';

function resolveHudStateLabel(state: HudStateId, tr: Translator): string {
  switch (state) {
    case 'hidden-armed':
      return tr.t('hud.state.armed');
    case 'listening':
      return tr.t('hud.state.listening');
    case 'transcribing':
      return tr.t('hud.state.transcribing');
    case 'cleanup':
      return tr.t('hud.state.cleanup');
    case 'insertion':
      return tr.t('hud.state.insertion');
    case 'error-silence':
      return tr.t('hud.state.errorSilence');
  }
}

export interface FloatingHudScreenProps {
  readonly debugStates?: boolean;
}

export function FloatingHudScreen({ debugStates }: FloatingHudScreenProps = {}) {
  const { snapshot, runAction, pushToast } = useBridge();
  const tr = useMemo(() => createTranslator(snapshot.locale), [snapshot.locale]);
  const dir = getDirection(snapshot.locale);
  const showDebugBar =
    debugStates ??
    (import.meta.env.DEV &&
      typeof window !== 'undefined' &&
      new URLSearchParams(window.location.search).get('debug') === '1');

  const activeState = snapshot.activeStates['screen-hud'];
  const dict = snapshot.dictation;

  const handleError = (err: unknown) => {
    pushToast({
      id: `hud-err-${Date.now()}`,
      text: err instanceof Error ? err.message : String(err),
      tone: 'error',
    });
  };

  const [audioSimulatorOn, setAudioSimulatorOn] = useState(false);
  const [simRms, setSimRms] = useState(Math.round(dict.hudPreviewRms * 100));
  const [rtlTranscript, setRtlTranscript] = useState(snapshot.locale === 'fa');
  const [noticeKind, setNoticeKind] = useState<HudNoticeKind>(
    dict.hudPreviewNoticeKind ?? 'copy-only',
  );

  useEffect(() => {
    setRtlTranscript(snapshot.locale === 'fa');
  }, [snapshot.locale]);

  useEffect(() => {
    if (!audioSimulatorOn) return undefined;
    const timer = window.setInterval(() => {
      if (isWindowBackgrounded()) return;
      setSimRms((prev) => {
        const next = 25 + ((prev + 19) % 68);
        return next;
      });
    }, 180);
    return () => {
      window.clearInterval(timer);
    };
  }, [audioSimulatorOn]);

  const effectiveCommitted = rtlTranscript
    ? 'لطفاً گزارش وضعیت امروز را برای تیم ارسال کن'
    : dict.hudPreviewCommitted;
  const effectiveVolatile = rtlTranscript
    ? 'در کانال مهندسی…'
    : dict.hudPreviewVolatile;

  return (
    <div
      className="sen-screen-root"
      data-layer="Screen_FloatingDictationHUD"
      data-state={activeState}
      data-testid="screen-hud"
      dir={dir}
      lang={snapshot.locale}
    >
      {showDebugBar ? (
        <div className="sen-screen-statebar">
          <span className="sen-screen-statebar-title">
            <WaveformIcon size={15} />
            <span>{tr.t('nav.screen.hud')}</span>
            <Badge mono>{activeState}</Badge>
          </span>
          <SegmentedControl
            ariaLabel={tr.t('nav.screen.hud')}
            value={activeState}
            data-testid="hud-state-switcher"
            onChange={(next) => {
              void runAction((b) => b.triggerDictationTest(next)).catch(handleError);
            }}
            options={SCREEN_STATE_INVENTORY['screen-hud'].map((s) => ({
              value: s,
              label: resolveHudStateLabel(s, tr),
            }))}
          />
        </div>
      ) : null}

      {/* Live Inline HUD Preview Stage */}
      <div className="sen-hud-preview-stage" data-testid="hud-preview-stage">
        <FloatingDictationHud
          inline
          phase={activeState}
          processingStyle={dict.processingStyle}
          position={dict.hudPosition}
          snapPosition={dict.hudSnapPosition}
          caretCoords={{ x: 24, y: 12 }}
          rmsLevel={simRms / 100}
          peakLevel={Math.min(1, simRms / 100 + 0.18)}
          autoLevel
          committedText={effectiveCommitted}
          volatileText={effectiveVolatile}
          locale={rtlTranscript ? 'fa' : snapshot.locale}
          rtl={rtlTranscript}
          ltrTokens={['Dictator', 'en-US']}
          lockedLocale={rtlTranscript ? 'fa-IR' : 'en-US'}
          engineLabel={dict.speechEngine}
          handsFreeLocked={dict.shortcutMode === 'Tap'}
          noticeKind={activeState === 'insertion' ? noticeKind : null}
          errorMessage={tr.t('hud.error.silenceDesc')}
          onNoticeDismiss={() => {
            pushToast({ id: 'hud-notice-done', text: tr.t('hud.preview.noticeFinished'), tone: 'info' });
          }}
          onErrorHoldComplete={() => {
            pushToast({ id: 'hud-error-done', text: tr.t('hud.preview.errorHoldFinished'), tone: 'info' });
          }}
        />
      </div>

      {/* Simulator & Style Controls */}
      <Card data-testid="hud-simulator-controls">
        <SectionHeader
          icon={<SlidersIcon size={16} />}
          title={tr.t('hud.preview.title')}
          subtitle={tr.t('hud.preview.subtitle')}
        />
        <SettingRow
          title={tr.t('hud.preview.audioSimulator')}
          description={tr.t('hud.preview.audioSimulatorHint')}
          actions={
            <div style={{ display: 'inline-flex', alignItems: 'center', gap: 10 }}>
              <Switch
                checked={audioSimulatorOn}
                label={tr.t('hud.preview.audioSimulator')}
                data-testid="hud-audio-sim-switch"
                onChange={setAudioSimulatorOn}
              />
              <Slider
                value={simRms}
                min={5}
                max={98}
                ariaLabel={tr.t('hud.preview.audioSimulator')}
                onChange={setSimRms}
              />
            </div>
          }
        />
        <SettingRow
          title={tr.t('hud.preview.rtlPreview')}
          description={tr.t('hud.preview.rtlPreviewHint')}
          actions={
            <Switch
              checked={rtlTranscript}
              label={tr.t('hud.preview.rtlPreview')}
              data-testid="hud-rtl-toggle"
              onChange={setRtlTranscript}
            />
          }
        />
        <SettingRow
          title={tr.t('hud.preview.placement')}
          actions={
            <SegmentedControl<HudPosition>
              ariaLabel={tr.t('hud.preview.placement')}
              value={dict.hudPosition}
              onChange={(hudPosition) => {
                void runAction((b) => b.updateDictationConfig({ hudPosition }))
                  .then(() => {
                    pushToast({
                      id: `hud-pos-${Date.now()}`,
                      text: tr.t('toast.settingApplied'),
                      tone: 'success',
                    });
                  })
                  .catch(handleError);
              }}
              options={[
                { value: 'top', label: tr.t('hud.preview.placementTop') },
                { value: 'bottom', label: tr.t('hud.preview.placementBottom') },
                { value: 'caret', label: tr.t('hud.preview.placementCaret') },
              ]}
            />
          }
        />
        <SettingRow
          title={tr.t('hud.preview.noticePreview')}
          actions={
            <SegmentedControl<HudNoticeKind>
              ariaLabel={tr.t('hud.preview.noticePreview')}
              value={noticeKind}
              data-testid="hud-notice-kind-switcher"
              onChange={(next) => {
                setNoticeKind(next);
                if (activeState !== 'insertion') {
                  void runAction((b) => b.triggerDictationTest('insertion')).catch(handleError);
                }
              }}
              options={[
                { value: 'copy-only', label: tr.t('hud.preview.noticeCopyOnly') },
                { value: 'secure-field', label: tr.t('hud.preview.noticePassword') },
                { value: 'focus-moved', label: tr.t('hud.preview.noticeFocusMoved') },
                { value: 'vm-desktop', label: tr.t('hud.preview.noticeVmDesktop') },
              ]}
            />
          }
        />
      </Card>

      {/* State-Specific Detail Cards */}
      {activeState === 'hidden-armed' && (
        <Card variant="dashed" data-layer="HudArmedState">
          <SectionHeader icon={<MicIcon size={16} />} title={tr.t('hud.state.ready')} />
          <p style={{ margin: 0, fontSize: 12.5, color: 'var(--text-secondary)' }}>
            {tr.t('hud.preview.waitingTalkKey')}
          </p>
        </Card>
      )}

      {activeState === 'listening' && (
        <Card data-layer="FloatingHudIndicator_Listening">
          <SectionHeader icon={<WaveformIcon size={16} />} title={tr.t('hud.state.listening')} />
          <SettingRow
            title={tr.t('hud.preview.liveWaveform')}
            description={tr.t('hud.preview.liveWaveformHint')}
          />
        </Card>
      )}

      {activeState === 'transcribing' && (
        <Card data-layer="LiveTranscriptPill">
          <SectionHeader
            icon={<WaveformIcon size={16} />}
            title={`${tr.t('hud.state.listening')} · ${rtlTranscript ? 'fa-IR' : 'en-US'}`}
          />
          <p style={{ margin: 0, fontSize: 12.5, color: 'var(--text-secondary)' }}>
            {tr.t('hud.preview.liveWordsHint')}
          </p>
        </Card>
      )}

      {activeState === 'cleanup' && (
        <Card data-layer="FloatingHudIndicator_Processing">
          <SectionHeader icon={<SparkleIcon size={16} />} title={tr.t('hud.preview.refiningText')} />
          <SettingRow
            title={tr.t('hud.preview.polishingTranscript')}
            description={tr.t('hud.preview.polishingHint')}
          />
        </Card>
      )}

      {activeState === 'insertion' && (
        <Card data-layer="TransientInsertionNoticeBanner">
          <SectionHeader icon={<CheckCircleIcon size={16} />} title={tr.t('hud.preview.inserted')} />
          <SettingRow
            title={tr.t('hud.insertion.passwordTitle')}
            description={tr.t('hud.preview.passwordProtected')}
          />
          <SettingRow
            title={tr.t('hud.insertion.copyOnlyTitle')}
            description={tr.t('hud.preview.savedToClipboard')}
          />
          <SettingRow
            title={tr.t('hud.insertion.focusMovedTitle')}
            description={tr.t('hud.preview.copiedWrongWindow')}
          />
        </Card>
      )}

      {activeState === 'error-silence' && (
        <Card variant="alert" data-layer="FloatingHudIndicator_Failed">
          <SectionHeader
            icon={<WarningTriangleIcon size={16} />}
            title={tr.t('hud.preview.noSpeechDetected')}
            actions={
              <Button
                size="sm"
                onClick={() => {
                  void runAction((b) => b.triggerDictationTest('listening')).catch(handleError);
                }}
              >
                {tr.t('hud.preview.retry')}
              </Button>
            }
          />
          <SettingRow
            title={tr.t('hud.preview.quietAudio')}
            description={tr.t('hud.preview.speakCloser')}
          />
        </Card>
      )}
    </div>
  );
}
