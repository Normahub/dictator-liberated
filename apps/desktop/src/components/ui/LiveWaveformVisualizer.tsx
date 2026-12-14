import { createTranslator, normalizeLocale } from '@dictator-liberated/i18n';
import { useCallback, useEffect, useRef, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import { isTauriRuntime } from '../../bridge/tauriBridge';
import { useMotion } from '../../theme';
import '../hud/hud.css';

export interface MicLevelSample {
  readonly level: number;
  readonly peak: number;
  readonly dbfs: number;
  readonly speaking: boolean;
  readonly device: string;
}

export interface LiveWaveformVisualizerProps {
  readonly active: boolean;
  readonly subscribeMicLevel?: (handler: (sample: MicLevelSample) => void) => () => void;
  readonly externalSample?: MicLevelSample | null;
  readonly onSpeechDetected?: (sample: MicLevelSample) => void;
  readonly quietLabel?: string;
  readonly speakingLabel?: string;
  readonly idleLabel?: string;
  readonly compact?: boolean;
  readonly className?: string;
  readonly 'data-testid'?: string;
}

const BAR_COUNT = 36;
const BAR_INDICES = Array.from({ length: BAR_COUNT }, (_, idx) => idx);
const SILENT_SCALE = 0.068; // ~3px out of 44px track height

function clamp01(value: number): number {
  if (!Number.isFinite(value)) return 0;
  return Math.max(0, Math.min(1, value));
}

function isRecord(val: unknown): val is Record<string, unknown> {
  return typeof val === 'object' && val !== null;
}

export function LiveWaveformVisualizer({
  active,
  subscribeMicLevel,
  externalSample,
  onSpeechDetected,
  quietLabel,
  speakingLabel,
  idleLabel,
  compact = false,
  className = '',
  'data-testid': dataTestId = 'live-waveform-visualizer',
}: LiveWaveformVisualizerProps) {
  const tr = createTranslator(
    normalizeLocale(
      (typeof document !== 'undefined' ? document.documentElement.getAttribute('lang') : null) ||
        'en',
    ),
  );
  const resolvedQuietLabel = quietLabel ?? tr.t('dictation.listeningPrompt');
  const resolvedSpeakingLabel = speakingLabel ?? tr.t('dictation.voiceDetected');
  const resolvedIdleLabel = idleLabel ?? tr.t('dictation.micReady');
  const { reducedMotion } = useMotion();
  const barRefs = useRef<(HTMLSpanElement | null)[]>([]);
  const historyRef = useRef<Float32Array>(new Float32Array(BAR_COUNT));
  const speakingRef = useRef(false);
  const quietHoldTimerRef = useRef<number | null>(null);
  const onSpeechRef = useRef(onSpeechDetected);
  onSpeechRef.current = onSpeechDetected;

  const [speaking, setSpeaking] = useState(false);

  const paintBars = useCallback((levels: Float32Array) => {
    for (let i = 0; i < BAR_COUNT; i += 1) {
      const el = barRefs.current[i];
      if (!el) continue;
      const val = clamp01(levels[i] ?? 0);
      const scale = val <= 0.03 ? SILENT_SCALE : Math.max(SILENT_SCALE, Math.min(1, 0.1 + val * 0.9));
      el.style.transform = `scaleY(${scale.toFixed(3)})`;
      el.dataset.tone = val >= 0.45 ? 'peak' : val > 0.04 ? 'mid' : 'silent';
    }
  }, []);

  const resetBars = useCallback(() => {
    historyRef.current.fill(0);
    paintBars(historyRef.current);
    if (quietHoldTimerRef.current !== null) {
      window.clearTimeout(quietHoldTimerRef.current);
      quietHoldTimerRef.current = null;
    }
    if (speakingRef.current) {
      speakingRef.current = false;
      setSpeaking(false);
    }
  }, [paintBars]);

  const pushSample = useCallback((sample: MicLevelSample) => {
    const energy = clamp01(Math.max(sample.level, sample.peak * 0.72));
    const buf = historyRef.current;
    for (let i = 0; i < BAR_COUNT - 1; i += 1) {
      buf[i] = buf[i + 1] ?? 0;
    }
    buf[BAR_COUNT - 1] = energy;
    paintBars(buf);

    if (sample.speaking || energy > 0.12) {
      if (quietHoldTimerRef.current !== null) {
        window.clearTimeout(quietHoldTimerRef.current);
        quietHoldTimerRef.current = null;
      }
      if (!speakingRef.current) {
        speakingRef.current = true;
        setSpeaking(true);
      }
      onSpeechRef.current?.(sample);
    } else if (speakingRef.current && quietHoldTimerRef.current === null) {
      quietHoldTimerRef.current = window.setTimeout(() => {
        quietHoldTimerRef.current = null;
        speakingRef.current = false;
        setSpeaking(false);
      }, 240);
    }
  }, [paintBars]);

  useEffect(() => {
    if (!active) {
      resetBars();
      return undefined;
    }

    let disposed = false;
    let unsub: (() => void) | null = null;

    if (subscribeMicLevel) {
      unsub = subscribeMicLevel((sample) => {
        if (!disposed) {
          pushSample(sample);
        }
      });
    } else if (isTauriRuntime()) {
      void listen<unknown>('dictator-liberated://mic-level', (evt) => {
        if (disposed || !isRecord(evt.payload)) return;
        const p = evt.payload;
        pushSample({
          level: typeof p.level === 'number' ? p.level : 0,
          peak: typeof p.peak === 'number' ? p.peak : 0,
          dbfs: typeof p.dbfs === 'number' ? p.dbfs : -96,
          speaking: typeof p.speaking === 'boolean' ? p.speaking : false,
          device: typeof p.device === 'string' ? p.device : '',
        });
      })
        .then((fn) => {
          if (disposed) {
            fn();
          } else {
            unsub = fn;
          }
        })
        .catch(() => undefined);
    }

    return () => {
      disposed = true;
      if (unsub) unsub();
      if (quietHoldTimerRef.current !== null) {
        window.clearTimeout(quietHoldTimerRef.current);
        quietHoldTimerRef.current = null;
      }
    };
  }, [active, subscribeMicLevel, pushSample, resetBars]);

  useEffect(() => {
    if (active && externalSample) {
      pushSample(externalSample);
    }
  }, [active, externalSample, pushSample]);

  return (
    <div
      className={[
        'sen-live-wave',
        compact ? 'is-compact' : '',
        active ? 'is-active' : 'is-idle',
        speaking ? 'is-speaking' : '',
        className,
      ]
        .filter(Boolean)
        .join(' ')}
      data-testid={dataTestId}
      data-active={active ? 'true' : 'false'}
      data-speaking={speaking ? 'true' : 'false'}
      data-reduced-motion={reducedMotion ? 'true' : 'false'}
    >
      <div className="sen-live-wave-head">
        <span
          className={`sen-live-wave-status ${
            !active ? 'is-idle' : speaking ? 'is-speaking' : 'is-quiet'
          }`}
          data-testid="live-waveform-status"
        >
          <span className="sen-live-wave-dot" aria-hidden="true" />
          <span>{!active ? resolvedIdleLabel : speaking ? resolvedSpeakingLabel : resolvedQuietLabel}</span>
        </span>
      </div>

      <div
        className="sen-live-wave-track"
        role="img"
        aria-label={speaking ? resolvedSpeakingLabel : active ? resolvedQuietLabel : resolvedIdleLabel}
      >
        {BAR_INDICES.map((idx) => (
          <span
            key={idx}
            ref={(node) => {
              barRefs.current[idx] = node;
            }}
            className="sen-live-wave-bar"
            data-tone="silent"
            style={{ transform: `scaleY(${SILENT_SCALE})` }}
          />
        ))}
      </div>
    </div>
  );
}
