import { useEffect, useMemo, useRef, useState, type CSSProperties } from 'react';
import { createTranslator, isRtlLocale } from '@dictator-liberated/i18n';
import { useMotion } from '../../theme';
import { AiParticleOrb } from '../../screens/s02_home/AiParticleOrb';
import { AudioWaveformBars } from './AudioWaveformBars';
import { LiveTranscriptPill } from './LiveTranscriptPill';
import { AlertTriangleIcon, MicGlyphIcon } from './icons';
import type { FloatingDictationHudProps, HudPhase, HudPosition, HudSnapPosition } from './types';
import './hud.css';

export type HudAnchorDirection = 'top' | 'bottom' | 'left' | 'right' | 'center';

const VALID_SNAPS: ReadonlySet<string> = new Set([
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

function normalizeSnapPosition(raw: unknown, fallbackPosition: HudPosition): HudSnapPosition {
  if (typeof raw === 'string') {
    const clean = raw.trim().toLowerCase().replace(/_/g, '-');
    if (VALID_SNAPS.has(clean)) {
      return clean as HudSnapPosition;
    }
    if (clean === 'top') return 'top-center';
    if (clean === 'bottom' || clean === 'caret' || clean === 'hidden') return 'bottom-center';
    if (clean === 'left') return 'center-left';
    if (clean === 'right') return 'center-right';
  }
  return fallbackPosition === 'top' ? 'top-center' : 'bottom-center';
}

function resolveHudAnchor(snap: HudSnapPosition): HudAnchorDirection {
  if (snap.startsWith('top-')) return 'top';
  if (snap.startsWith('bottom-')) return 'bottom';
  if (snap === 'center-left') return 'left';
  if (snap === 'center-right') return 'right';
  return 'center';
}

function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

export function FloatingDictationHud({
  phase,
  processingStyle = 'Flow',
  position = 'top',
  snapPosition,
  caretCoords = null,
  rmsLevel = 0.3,
  peakLevel = 0.45,
  autoLevel = true,
  committedText = '',
  volatileText = '',
  locale = 'en',
  rtl,
  ltrTokens,
  lockedLocale,
  engineLabel,
  handsFreeLocked = false,
  noticeDetail,
  errorMessage,
  onErrorHoldComplete,
  inline = false,
  className = '',
}: FloatingDictationHudProps) {
  const { reducedMotion } = useMotion();
  const tr = useMemo(() => createTranslator(locale), [locale]);
  const [eventVisibility, setEventVisibility] = useState<{
    readonly visible: boolean;
    readonly position?: HudSnapPosition;
  } | null>(null);
  const [liveMicSample, setLiveMicSample] = useState<{
    readonly level: number;
    readonly peak: number;
    readonly speaking: boolean;
  } | null>(null);
  const [speakingHold, setSpeakingHold] = useState(false);

  useEffect(() => {
    if (phase !== 'listening') {
      setSpeakingHold(false);
      return undefined;
    }
    if (liveMicSample?.speaking) {
      setSpeakingHold(true);
      return undefined;
    }
    if (!speakingHold) {
      return undefined;
    }
    const timer = window.setTimeout(() => {
      setSpeakingHold(false);
    }, 380);
    return () => {
      window.clearTimeout(timer);
    };
  }, [phase, liveMicSample?.speaking, speakingHold]);

  const isSpeakingActive =
    phase === 'listening' &&
    (Boolean(liveMicSample?.speaking) || speakingHold || (!isTauriRuntime() && rmsLevel >= 0.35));

  useEffect(() => {
    if (phase !== 'error-silence' || !onErrorHoldComplete) {
      return undefined;
    }
    const timer = window.setTimeout(() => {
      onErrorHoldComplete();
    }, 600);
    return () => {
      window.clearTimeout(timer);
    };
  }, [phase, onErrorHoldComplete]);

  useEffect(() => {
    if (inline || !isTauriRuntime()) {
      return undefined;
    }
    const state = { cancelled: false };
    let unlistenVisibility: (() => void) | undefined;
    let unlistenMic: (() => void) | undefined;

    const isCancelled = () => state.cancelled;
    void import('@tauri-apps/api/event')
      .then(async ({ listen }) => {
        const u1 = await listen<unknown>('dictator-liberated://hud-visibility', (event) => {
          if (isCancelled() || !event.payload || typeof event.payload !== 'object') return;
          const payload = event.payload as {
            readonly visible?: unknown;
            readonly position?: unknown;
            readonly solid?: unknown;
          };
          if (typeof payload.solid === 'boolean') {
            if (payload.solid) {
              document.documentElement.dataset.overlaySolidRuntime = 'true';
            } else {
              delete document.documentElement.dataset.overlaySolidRuntime;
            }
          }
          const visible = typeof payload.visible === 'boolean' ? payload.visible : true;
          const mappedPos =
            typeof payload.position === 'string'
              ? normalizeSnapPosition(payload.position, position)
              : undefined;
          setEventVisibility({ visible, position: mappedPos });
        });
        if (isCancelled()) {
          u1();
          return;
        }
        unlistenVisibility = u1;

        const u2 = await listen<unknown>('dictator-liberated://mic-level', (event) => {
          if (isCancelled() || !event.payload || typeof event.payload !== 'object') return;
          const payload = event.payload as {
            readonly level?: unknown;
            readonly peak?: unknown;
            readonly speaking?: unknown;
          };
          const level = typeof payload.level === 'number' ? Math.max(0, Math.min(1, payload.level)) : 0;
          const peak =
            typeof payload.peak === 'number' ? Math.max(0, Math.min(1, payload.peak)) : level;
          const speaking =
            typeof payload.speaking === 'boolean' ? payload.speaking : level > 0.04;
          setLiveMicSample({ level, peak, speaking });
        });
        if (isCancelled()) {
          u1();
          u2();
          unlistenVisibility = undefined;
          return;
        }
        unlistenMic = u2;
      })
      .catch(() => {
        // Ignore in standalone preview environments without event capability
        unlistenVisibility?.();
        unlistenVisibility = undefined;
        unlistenMic?.();
        unlistenMic = undefined;
      });

    return () => {
      state.cancelled = true;
      unlistenVisibility?.();
      unlistenMic?.();
    };
  }, [inline, position]);

  const prevPhaseRef = useRef<HudPhase>(phase);
  useEffect(() => {
    const prev = prevPhaseRef.current;
    prevPhaseRef.current = phase;
    if (prev === 'hidden-armed' && phase !== 'hidden-armed') {
      setEventVisibility((current) =>
        current !== null && !current.visible
          ? { visible: true, position: current.position }
          : current,
      );
    }
  }, [phase]);

  const resolvedRtl = rtl ?? isRtlLocale(locale);
  const isHiddenByPhase = phase === 'hidden-armed';
  const hudVisible =
    !inline && isTauriRuntime()
      ? eventVisibility === null
        ? !isHiddenByPhase
        : eventVisibility.visible && !isHiddenByPhase
      : !isHiddenByPhase;
  const anchorRef = useRef<HTMLDivElement | null>(null);
  const capsuleRef = useRef<HTMLDivElement | null>(null);

  // WebKitGTK 2.54+ on Wayland transparent windows repaints only the dirty sub-region
  // (e.g. the 32x32 orb <canvas>) unless the full capsule bounds are invalidated per frame.
  useEffect(() => {
    if (inline || !hudVisible || !isTauriRuntime() || typeof window === 'undefined') {
      return undefined;
    }
    const capsule = capsuleRef.current;
    const anchorEl = anchorRef.current;
    if (!capsule && !anchorEl) {
      return undefined;
    }
    if (typeof window.requestAnimationFrame !== 'function') {
      return undefined;
    }
    let rafId = 0;
    let tick = 0;
    let lastFrame = 0;
    const isHidden = () =>
      typeof document !== 'undefined' &&
      (document.hidden || document.visibilityState === 'hidden');

    const step = (now: number) => {
      rafId = 0;
      if (isHidden()) {
        return;
      }
      if (lastFrame === 0 || now - lastFrame >= 33) {
        lastFrame = now;
        tick = (tick + 1) & 1;
        const val = tick === 0 ? '0px solid transparent' : '0.5px solid rgba(128, 128, 128, 0.01)';
        if (capsule) capsule.style.outline = val;
        if (anchorEl) anchorEl.style.outline = val;
      }
      rafId = window.requestAnimationFrame(step);
    };

    const scheduleIfVisible = () => {
      if (isHidden()) {
        if (rafId) {
          window.cancelAnimationFrame(rafId);
          rafId = 0;
        }
        return;
      }
      if (!rafId) {
        lastFrame = 0;
        rafId = window.requestAnimationFrame(step);
      }
    };

    scheduleIfVisible();
    if (typeof document !== 'undefined') {
      document.addEventListener('visibilitychange', scheduleIfVisible);
    }
    return () => {
      if (typeof document !== 'undefined') {
        document.removeEventListener('visibilitychange', scheduleIfVisible);
      }
      if (rafId) {
        window.cancelAnimationFrame(rafId);
      }
      if (capsule) capsule.style.outline = '';
      if (anchorEl) anchorEl.style.outline = '';
    };
  }, [inline, hudVisible]);
  const resolvedSnapPosition = normalizeSnapPosition(
    eventVisibility?.position ?? snapPosition,
    position,
  );
  const anchor = resolveHudAnchor(resolvedSnapPosition);
  const styleSlug = processingStyle.toLowerCase();

  const caretStyle: CSSProperties | undefined =
    position === 'caret' && caretCoords
      ? {
          transform: `translate3d(${Math.round(caretCoords.x)}px, ${Math.round(caretCoords.y)}px, 0)`,
        }
      : undefined;

  const processingClass =
    phase === 'cleanup' && !reducedMotion
      ? `sen-hud-style--${styleSlug}`
      : 'sen-hud-style--static';

  const layerName =
    phase === 'hidden-armed'
      ? 'HudArmedState'
      : phase === 'listening'
        ? 'FloatingHudIndicator_Listening'
        : phase === 'transcribing'
          ? 'FloatingHudIndicator_Transcribing'
          : phase === 'cleanup'
            ? 'FloatingHudIndicator_Processing'
            : phase === 'insertion'
              ? 'FloatingHudIndicator_Done'
              : 'FloatingHudIndicator_Failed';

  const hasTranscript = committedText.length > 0 || volatileText.length > 0;

  return (
    <div
      className={`sen-hud-viewport ${inline ? 'is-inline' : ''} sen-hud-pos--${position} ${hudVisible ? 'is-visible' : 'is-hidden'} ${reducedMotion ? 'is-reduced-motion' : ''} ${className}`.trim()}
      data-layer="Screen_FloatingDictationHUD"
      data-testid="floating-dictation-hud"
      data-hud-phase={phase}
      data-hud-style={processingStyle}
      data-hud-position={position}
      data-hud-snap={resolvedSnapPosition}
      data-hud-anchor={anchor}
      data-hud-visible={hudVisible ? 'true' : 'false'}
      data-visible={hudVisible ? 'true' : 'false'}
      data-reduced-motion={reducedMotion ? 'true' : 'false'}
      data-motion-effects={reducedMotion ? 'disabled' : 'active'}
      dir={resolvedRtl ? 'rtl' : 'ltr'}
      aria-hidden={hudVisible ? undefined : 'true'}
    >
      <div ref={anchorRef} className="sen-hud-anchor" style={caretStyle}>
        {hasTranscript &&
        (phase === 'listening' ||
          phase === 'transcribing' ||
          phase === 'cleanup' ||
          phase === 'insertion') ? (
          <LiveTranscriptPill
            committedText={committedText}
            volatileText={volatileText}
            live={phase === 'listening' || phase === 'transcribing'}
            rtl={resolvedRtl}
            locale={locale}
            ltrTokens={ltrTokens}
          />
        ) : null}

        <div
          ref={capsuleRef}
          className={`sen-hud-capsule motion-hud ${processingClass} sen-hud-phase--${phase} ${reducedMotion ? 'is-reduced-motion' : ''}`}
          data-layer={layerName}
          data-testid="hud-indicator-capsule"
          data-hud-visible={hudVisible ? 'true' : 'false'}
          data-hud-anchor={anchor}
          data-speaking={isSpeakingActive ? 'true' : 'false'}
        >
          {phase === 'cleanup' && !reducedMotion ? (
            <span className="sen-hud-effect-clip" aria-hidden="true">
              <span
                className={`sen-hud-effect-layer sen-hud-effect--${styleSlug}`}
                data-testid={`hud-effect-${styleSlug}`}
                aria-hidden="true"
              />
            </span>
          ) : null}

          <div className="sen-hud-capsule-inner">
            {(phase === 'listening' || phase === 'transcribing') && (
              <>
                <span
                  className="sen-hud-orb-slot"
                  data-testid="hud-ai-particle-orb"
                  data-speaking={isSpeakingActive ? 'true' : 'false'}
                  aria-hidden="true"
                >
                  <AiParticleOrb
                    mode="active"
                    size={32}
                    audioLevel={!inline && liveMicSample ? liveMicSample.level : rmsLevel}
                  />
                </span>
                <AudioWaveformBars
                  active
                  barCount={inline ? 7 : 16}
                  rmsLevel={!inline && liveMicSample ? liveMicSample.level : rmsLevel}
                  peakLevel={!inline && liveMicSample ? liveMicSample.peak : peakLevel}
                  speaking={isSpeakingActive}
                  autoLevel={autoLevel}
                  locale={locale}
                  label={tr.t('hud.aria.inputLevel')}
                />
                <span className="sen-hud-text-area">
                  <span
                    className={`sen-hud-status-label ${isSpeakingActive ? 'is-speaking' : ''}`.trim()}
                    data-testid="hud-status-label"
                  >
                    {phase === 'listening'
                      ? isSpeakingActive
                        ? tr.t('hud.state.speaking')
                        : handsFreeLocked
                          ? tr.t('hud.state.listeningHandsFree')
                          : tr.t('hud.state.listening')
                      : tr.t('hud.state.transcribing')}
                  </span>
                  {lockedLocale ? (
                    <bdi dir="ltr" className="sen-hud-meta-chip" data-testid="hud-locked-locale">
                      {lockedLocale}
                    </bdi>
                  ) : null}
                  {engineLabel ? (
                    <bdi dir="ltr" className="sen-hud-meta-chip is-subtle">
                      {engineLabel}
                    </bdi>
                  ) : null}
                </span>
              </>
            )}

            {phase === 'cleanup' && (
              <>
                <span className="sen-hud-orb-slot" aria-hidden="true">
                  <AiParticleOrb mode="ready" size={30} />
                </span>
                <span className="sen-hud-text-area">
                  <span className="sen-hud-status-label">{tr.t('hud.notice.refiningTranscript')}</span>
                  <span className="sen-hud-meta-chip" data-testid="hud-processing-style-badge">
                    {reducedMotion ? tr.t('hud.notice.staticMode') : processingStyle}
                  </span>
                </span>
              </>
            )}

            {phase === 'insertion' && (
              <>
                <span
                  className="sen-hud-orb-slot"
                  data-testid="hud-ai-particle-orb"
                  aria-hidden="true"
                >
                  <AiParticleOrb mode="idle" size={32} audioLevel={0} />
                </span>
                <AudioWaveformBars
                  active={false}
                  barCount={inline ? 7 : 16}
                  rmsLevel={0}
                  peakLevel={0}
                  speaking={false}
                  autoLevel={false}
                  locale={locale}
                  label={tr.t('hud.notice.transcriptInserted')}
                />
                {noticeDetail ? (
                  <span className="sen-hud-text-area">
                    <span className="sen-hud-status-label" data-testid="hud-notice-detail">
                      {noticeDetail}
                    </span>
                  </span>
                ) : null}
              </>
            )}

            {phase === 'error-silence' && (
              <>
                <span className="sen-hud-phase-icon is-danger" aria-hidden="true">
                  <AlertTriangleIcon size={17} />
                </span>
                <span className="sen-hud-status-label">
                  {errorMessage &&
                  /whisper|engine|vm|workspace|model|transcrib|install|setup|ready/i.test(
                    errorMessage,
                  )
                    ? tr.t('hud.notice.engineNotReady')
                    : errorMessage && !/no speech|silence|threshold|quiet|short/i.test(errorMessage)
                      ? tr.t('hud.notice.unavailable')
                      : tr.t('hud.preview.noSpeechDetected')}
                </span>
              </>
            )}

            {phase === 'hidden-armed' && (
              <>
                <span className="sen-hud-phase-icon" aria-hidden="true">
                  <MicGlyphIcon size={15} />
                </span>
                <span className="sen-hud-status-label">{tr.t('hud.state.ready')}</span>
              </>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
