import { useEffect, useMemo, useRef } from 'react';
import { createTranslator } from '@dictator-liberated/i18n';
import { listen } from '@tauri-apps/api/event';
import { isTauriRuntime } from '../../bridge/tauriBridge';
import { useMotion } from '../../theme';
import { MicGlyphIcon } from './icons';
import type { AudioWaveformBarsProps } from './types';

const BAR_WEIGHTS = [0.48, 0.78, 1.0, 0.68, 0.94, 0.72, 0.44] as const;

function clamp01(value: number): number {
  if (!Number.isFinite(value)) {
    return 0;
  }
  return Math.max(0, Math.min(1, value));
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null;
}

export function AudioWaveformBars({
  active,
  rmsLevel = 0.25,
  peakLevel = 0.35,
  speaking,
  autoLevel = true,
  barCount = 7,
  label,
  locale = 'en',
}: AudioWaveformBarsProps & { readonly locale?: string }) {
  const { reducedMotion } = useMotion();
  const tr = useMemo(() => createTranslator(locale), [locale]);
  const resolvedLabel = label ?? tr.t('hud.aria.inputLevel');
  const barRefs = useRef<(HTMLSpanElement | null)[]>([]);
  const targetRef = useRef({
    rms: clamp01(rmsLevel),
    peak: clamp01(peakLevel),
    speaking: speaking ?? rmsLevel > 0.04,
  });
  const liveHistoryRef = useRef<number[]>([]);
  const hasLiveStreamRef = useRef(false);
  const levelStateRef = useRef({
    noiseFloor: 0.06,
    speechPeak: 0.35,
    smoothed: 0.18,
    lastTs: 0,
  });

  useEffect(() => {
    if (!hasLiveStreamRef.current) {
      targetRef.current = {
        rms: clamp01(rmsLevel),
        peak: clamp01(peakLevel),
        speaking: speaking ?? rmsLevel > 0.04,
      };
    }
  }, [rmsLevel, peakLevel, speaking]);

  useEffect(() => {
    if (!active || !isTauriRuntime()) {
      hasLiveStreamRef.current = false;
      liveHistoryRef.current = [];
      return undefined;
    }

    let disposed = false;
    let unlisten: (() => void) | null = null;

    void listen<unknown>('dictator-liberated://mic-level', (evt) => {
      if (disposed || !isRecord(evt.payload)) return;
      const level = clamp01(typeof evt.payload.level === 'number' ? evt.payload.level : 0);
      const peak = clamp01(typeof evt.payload.peak === 'number' ? evt.payload.peak : level);
      const isSpeaking =
        typeof evt.payload.speaking === 'boolean' ? evt.payload.speaking : level > 0.04;
      hasLiveStreamRef.current = true;
      targetRef.current = { rms: level, peak, speaking: isSpeaking };
      const buf = liveHistoryRef.current;
      buf.push(isSpeaking ? Math.max(0.14, level, peak * 0.85) : Math.max(level, peak * 0.55));
      if (buf.length > barCount) {
        buf.shift();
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
      hasLiveStreamRef.current = false;
      liveHistoryRef.current = [];
      if (unlisten) {
        unlisten();
      }
    };
  }, [active, barCount]);

  const weights = useMemo(() => {
    const out: number[] = [];
    for (let i = 0; i < barCount; i += 1) {
      out.push(BAR_WEIGHTS[i % BAR_WEIGHTS.length] ?? 0.65);
    }
    return out;
  }, [barCount]);

  useEffect(() => {
    if (reducedMotion || !active) {
      return undefined;
    }

    const state = levelStateRef.current;
    let rafId = 0;
    let lastFrame = 0;
    const isHidden = () =>
      typeof document !== 'undefined' &&
      (document.hidden || document.visibilityState === 'hidden');

    const tick = (now: number) => {
      rafId = 0;
      if (isHidden()) {
        return;
      }
      if (lastFrame > 0 && now - lastFrame < 33) {
        rafId = window.requestAnimationFrame(tick);
        return;
      }
      lastFrame = now;
      const dtSec = state.lastTs > 0 ? Math.min(0.1, (now - state.lastTs) / 1000) : 1 / 30;
      state.lastTs = now;

      const { rms, peak, speaking: isSpeaking } = targetRef.current;
      const rawEnergy = Math.max(rms, peak * 0.82);

      if (autoLevel) {
        // Ambient noise floor tracks 0.3s fall / 6.0s rise
        const floorRate = rawEnergy < state.noiseFloor ? dtSec / 0.3 : dtSec / 6.0;
        state.noiseFloor += (rawEnergy - state.noiseFloor) * Math.min(1, floorRate);

        // Speech peak tracks 40ms attack / 3.0s release with >= 0.18 dynamic span
        const peakRate = rawEnergy > state.speechPeak ? dtSec / 0.04 : dtSec / 3.0;
        state.speechPeak += (rawEnergy - state.speechPeak) * Math.min(1, peakRate);
      }

      const span = Math.max(0.18, state.speechPeak - state.noiseFloor);
      const normalized = autoLevel
        ? clamp01((rawEnergy - state.noiseFloor) / span)
        : clamp01(rawEnergy);

      state.smoothed += (normalized - state.smoothed) * Math.min(1, dtSec * 18);

      const phaseSec = now / 1000;
      const liveBuf = liveHistoryRef.current;
      const usingLiveBuf = hasLiveStreamRef.current && liveBuf.length > 0;
      for (let i = 0; i < barRefs.current.length; i += 1) {
        const el = barRefs.current[i];
        if (!el) {
          continue;
        }
        const weight = weights[i] ?? 0.65;
        let scale: number;
        if (usingLiveBuf) {
          const histIdx = liveBuf.length - barCount + i;
          const histVal = histIdx >= 0 ? (liveBuf[histIdx] ?? 0) : 0;
          const isBarActive = isSpeaking && histVal > 0.08;
          scale = !isBarActive && histVal <= 0.04 ? 0.14 : Math.max(0.16, Math.min(1, 0.16 + histVal * 0.84));
          el.dataset.active = isBarActive ? 'true' : 'false';
          el.style.transform = `scaleY(${scale.toFixed(3)})`;
          el.style.opacity = isBarActive ? (0.72 + scale * 0.28).toFixed(3) : (0.32 + scale * 0.35).toFixed(3);
          continue;
        } else {
          const ripple = 0.82 + 0.18 * Math.sin(phaseSec * 7.5 + i * 0.95);
          scale = Math.max(0.16, Math.min(1, 0.16 + state.smoothed * weight * ripple * 0.84));
          el.dataset.active = isSpeaking && state.smoothed > 0.12 ? 'true' : 'false';
        }
        el.style.transform = `scaleY(${scale.toFixed(3)})`;
        el.style.opacity = (0.48 + scale * 0.52).toFixed(3);
      }

      rafId = window.requestAnimationFrame(tick);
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
        rafId = window.requestAnimationFrame(tick);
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
      state.lastTs = 0;
    };
  }, [active, autoLevel, barCount, reducedMotion, weights]);

  if (reducedMotion) {
    return (
      <span
        className="sen-hud-static-glyph"
        role="img"
        aria-label={resolvedLabel}
        data-testid="hud-waveform-frozen"
        data-frozen="true"
      >
        <MicGlyphIcon size={15} />
        <span className="sen-hud-static-meter" aria-hidden="true">
          <span className="sen-hud-static-bar" />
          <span className="sen-hud-static-bar is-tall" />
          <span className="sen-hud-static-bar" />
        </span>
      </span>
    );
  }

  return (
    <span
      className={`sen-hud-eq ${active ? 'is-active' : 'is-idle'}`}
      role="img"
      aria-label={resolvedLabel}
      data-testid="hud-waveform-bars"
      data-frozen="false"
      data-speaking={speaking ? 'true' : 'false'}
      data-auto-level={autoLevel ? 'true' : 'false'}
    >
      {weights.map((weight, index) => {
        const initialScale = active ? Math.max(0.22, Math.min(1, 0.24 + weight * rmsLevel * 0.76)) : 0.22;
        return (
          <span
            key={index}
            ref={(node) => {
              barRefs.current[index] = node;
            }}
            className="sen-hud-eq-bar"
            style={{
              transform: `scaleY(${initialScale.toFixed(3)})`,
              opacity: active ? 0.92 : 0.5,
            }}
          />
        );
      })}
    </span>
  );
}
