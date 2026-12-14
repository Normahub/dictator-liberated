import { useCallback, useEffect, useRef } from 'react';
import { useMotion, useTheme } from '../../theme';

export type ParticleOrbMode = 'ready' | 'active' | 'idle' | 'error';

export interface AiParticleOrbProps {
  readonly mode: ParticleOrbMode;
  readonly size?: number;
  readonly audioLevel?: number;
}

interface ParticleSeed {
  readonly theta: number;
  readonly phi: number;
  readonly radiusJitter: number;
  readonly sizeWeight: number;
  readonly phase: number;
  readonly ringSlot: number;
}

type RgbTuple = readonly [number, number, number];

const PARTICLE_COUNT = 56;
const GOLDEN_ANGLE = Math.PI * (3 - Math.sqrt(5));

const PARTICLE_SEEDS: readonly ParticleSeed[] = Array.from({ length: PARTICLE_COUNT }, (_, i) => {
  const y = 1 - (i / (PARTICLE_COUNT - 1)) * 2;
  const phi = Math.acos(Math.max(-1, Math.min(1, y)));
  const theta = GOLDEN_ANGLE * i;
  return {
    theta,
    phi,
    radiusJitter: 0.86 + ((i * 37) % 26) / 100,
    sizeWeight: 0.72 + ((i * 19) % 52) / 100,
    phase: (i / PARTICLE_COUNT) * Math.PI * 2,
    ringSlot: i % 3,
  };
});

function parseCssColor(raw: string, fallback: RgbTuple): RgbTuple {
  const trimmed = raw.trim();
  if (!trimmed) return fallback;

  if (trimmed.startsWith('#')) {
    const hex = trimmed.slice(1);
    if (hex.length === 3) {
      const r = parseInt((hex[0] ?? '0') + (hex[0] ?? '0'), 16);
      const g = parseInt((hex[1] ?? '0') + (hex[1] ?? '0'), 16);
      const b = parseInt((hex[2] ?? '0') + (hex[2] ?? '0'), 16);
      if (!Number.isNaN(r) && !Number.isNaN(g) && !Number.isNaN(b)) {
        return [r, g, b];
      }
    } else if (hex.length >= 6) {
      const r = parseInt(hex.slice(0, 2), 16);
      const g = parseInt(hex.slice(2, 4), 16);
      const b = parseInt(hex.slice(4, 6), 16);
      if (!Number.isNaN(r) && !Number.isNaN(g) && !Number.isNaN(b)) {
        return [r, g, b];
      }
    }
  }

  const rgbMatch = /^rgba?\(\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)/i.exec(trimmed);
  if (rgbMatch) {
    const r = Number(rgbMatch[1]);
    const g = Number(rgbMatch[2]);
    const b = Number(rgbMatch[3]);
    if (!Number.isNaN(r) && !Number.isNaN(g) && !Number.isNaN(b)) {
      return [r, g, b];
    }
  }

  return fallback;
}

function mixRgb(a: RgbTuple, b: RgbTuple, weightB: number): RgbTuple {
  const t = Math.max(0, Math.min(1, weightB));
  return [
    Math.round(a[0] * (1 - t) + b[0] * t),
    Math.round(a[1] * (1 - t) + b[1] * t),
    Math.round(a[2] * (1 - t) + b[2] * t),
  ];
}

function rgba([r, g, b]: RgbTuple, alpha: number): string {
  return `rgba(${r}, ${g}, ${b}, ${Math.max(0, Math.min(1, alpha)).toFixed(3)})`;
}

interface PaletteColors {
  readonly mineralPrimary: RgbTuple;
  readonly mineralSecondary: RgbTuple;
  readonly accentTint: RgbTuple;
  readonly haloAlpha: number;
  readonly baseAlpha: number;
}

function readTokenPalette(el: HTMLElement | null, mode: ParticleOrbMode, isDark: boolean): PaletteColors {
  const style =
    typeof window !== 'undefined' && typeof window.getComputedStyle === 'function'
      ? window.getComputedStyle(el ?? document.documentElement)
      : null;

  // Pure achromatic crisp monochrome mineral base:
  // Light: dark-graphite (#141414 / #525252), Dark: silver-white (#F2F2F2 / #A3A3A3)
  const lightGraphite: RgbTuple = [20, 20, 20]; // #141414
  const lightMidGraphite: RgbTuple = [82, 82, 82]; // #525252
  const darkSilverWhite: RgbTuple = [242, 242, 242]; // #F2F2F2
  const darkSilverMid: RgbTuple = [163, 163, 163]; // #A3A3A3

  const mineralPrimary = parseCssColor(
    style?.getPropertyValue('--text-primary') ?? '',
    isDark ? darkSilverWhite : lightGraphite,
  );
  const mineralSecondary = parseCssColor(
    style?.getPropertyValue('--text-secondary') ?? '',
    isDark ? darkSilverMid : lightMidGraphite,
  );

  // Sparse restrained semantic cues only for status / error
  const healthyCue = mixRgb(
    mineralPrimary,
    parseCssColor(style?.getPropertyValue('--accent-healthy') ?? '', isDark ? [110, 175, 138] : [45, 118, 78]),
    0.34,
  );
  const errorCue = mixRgb(
    mineralPrimary,
    parseCssColor(style?.getPropertyValue('--accent-destructive') ?? '', isDark ? [210, 96, 96] : [175, 48, 48]),
    0.42,
  );

  switch (mode) {
    case 'ready':
      return {
        mineralPrimary,
        mineralSecondary,
        accentTint: healthyCue,
        haloAlpha: isDark ? 0.12 : 0.08,
        baseAlpha: 0.92,
      };
    case 'active':
      return {
        mineralPrimary,
        mineralSecondary,
        accentTint: mineralPrimary,
        haloAlpha: isDark ? 0.16 : 0.1,
        baseAlpha: 0.96,
      };
    case 'error':
      return {
        mineralPrimary,
        mineralSecondary,
        accentTint: errorCue,
        haloAlpha: isDark ? 0.16 : 0.1,
        baseAlpha: 0.92,
      };
    case 'idle':
    default:
      return {
        mineralPrimary,
        mineralSecondary,
        accentTint: mineralSecondary,
        haloAlpha: isDark ? 0.08 : 0.05,
        baseAlpha: 0.68,
      };
  }
}

interface ProjectedParticle {
  idx: number;
  sx: number;
  sy: number;
  z: number;
  depthNorm: number;
  sizeWeight: number;
  role: 0 | 1 | 2;
}

const PROJECTED_BUFFER: ProjectedParticle[] = Array.from({ length: PARTICLE_COUNT }, (_, idx) => ({
  idx,
  sx: 0,
  sy: 0,
  z: 0,
  depthNorm: 0,
  sizeWeight: 1,
  role: idx % 5 === 0 ? 0 : idx % 2 === 0 ? 1 : 2,
}));

// Pre-allocated zero-GC scratch buffers for foreground lightning arcs
const FOREGROUND_INDICES = new Int16Array(PARTICLE_COUNT);
const BOLT_X = new Float32Array(7);
const BOLT_Y = new Float32Array(7);
const FORK_X = new Float32Array(4);
const FORK_Y = new Float32Array(4);

function hashSigned(seed: number): number {
  let x = (seed | 0) ^ 0x9e3779b9;
  x = Math.imul(x ^ (x >>> 16), 0x85ebca6b);
  x = Math.imul(x ^ (x >>> 13), 0xc2b2ae35);
  x = x ^ (x >>> 16);
  return ((x & 0xffff) / 32767.5) - 1;
}

function strokePolyline(
  ctx: CanvasRenderingContext2D,
  xs: Float32Array,
  ys: Float32Array,
  pointCount: number,
): void {
  ctx.beginPath();
  ctx.moveTo(xs[0] ?? 0, ys[0] ?? 0);
  for (let i = 1; i < pointCount; i += 1) {
    ctx.lineTo(xs[i] ?? 0, ys[i] ?? 0);
  }
  ctx.stroke();
}

function compareProjectedByZ(a: ProjectedParticle, b: ProjectedParticle): number {
  return a.z - b.z;
}

interface MicEventPayload {
  readonly level?: number;
  readonly peak?: number;
  readonly speaking?: boolean;
}

export function AiParticleOrb({ mode, size = 112, audioLevel }: AiParticleOrbProps) {
  const { reducedMotion } = useMotion();
  const { resolvedTheme } = useTheme();
  const shellRef = useRef<HTMLSpanElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const paletteRef = useRef<ReturnType<typeof readTokenPalette> | null>(null);
  const paletteKeyRef = useRef<string>('');
  const propAudioLevelRef = useRef<number | undefined>(audioLevel);
  const inViewRef = useRef<boolean>(true);
  const pad = Math.max(10, Math.ceil(size * 0.24));
  const canvasSize = size + pad * 2;
  const springRef = useRef<{
    scaleDisp: number;
    scaleVel: number;
    voiceEnergy: number;
    targetLevel: number;
    targetPeak: number;
    lastMicMs: number;
    lastTickMs: number;
    accumRotY: number;
    crackleEpoch: number;
    lastCrackleMs: number;
  }>({
    scaleDisp: 0,
    scaleVel: 0,
    voiceEnergy: 0,
    targetLevel: 0,
    targetPeak: 0,
    lastMicMs: 0,
    lastTickMs: 0,
    accumRotY: 0.45,
    crackleEpoch: 1,
    lastCrackleMs: 0,
  });

  const isDark = resolvedTheme === 'dark';

  useEffect(() => {
    propAudioLevelRef.current = audioLevel;
    if (audioLevel !== undefined && Number.isFinite(audioLevel)) {
      const clamped = Math.max(0, Math.min(1, audioLevel));
      springRef.current.targetLevel = clamped;
      springRef.current.targetPeak = clamped;
      springRef.current.lastMicMs = typeof performance !== 'undefined' ? performance.now() : Date.now();
      if (reducedMotion) {
        springRef.current.voiceEnergy = clamped;
      }
    }
  }, [audioLevel, reducedMotion]);

  useEffect(() => {
    if (typeof window === 'undefined' || !('__TAURI_INTERNALS__' in window)) {
      return undefined;
    }
    let cancelled = false;
    let unlistenFn: (() => void) | null = null;

    void import('@tauri-apps/api/event')
      .then(({ listen }) =>
        listen<MicEventPayload>('dictator-liberated://mic-level', (event) => {
          if (cancelled) return;
          if (typeof document !== 'undefined' && document.hidden) return;
          if (!inViewRef.current) return;
          const payload = event.payload;
          const rawLevel = typeof payload.level === 'number' && Number.isFinite(payload.level)
            ? payload.level
            : 0;
          const rawPeak = typeof payload.peak === 'number' && Number.isFinite(payload.peak)
            ? payload.peak
            : rawLevel;
          const clampedLevel = Math.max(0, Math.min(1, rawLevel));
          const clampedPeak = Math.max(0, Math.min(1, rawPeak));
          springRef.current.targetLevel = clampedLevel;
          springRef.current.targetPeak = clampedPeak;
          springRef.current.lastMicMs =
            typeof performance !== 'undefined' ? performance.now() : Date.now();
        }),
      )
      .then((unlisten) => {
        if (cancelled) {
          unlisten();
        } else {
          unlistenFn = unlisten;
        }
      })
      .catch(() => undefined);

    return () => {
      cancelled = true;
      unlistenFn?.();
    };
  }, []);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    paletteRef.current = readTokenPalette(canvas, mode, isDark);
    paletteKeyRef.current = `${mode}:${isDark ? 'dark' : 'light'}`;

    if (typeof MutationObserver === 'undefined' || typeof document === 'undefined') {
      return undefined;
    }
    const observer = new MutationObserver(() => {
      const target = canvasRef.current;
      if (target) {
        paletteRef.current = readTokenPalette(target, mode, isDark);
      }
    });
    observer.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ['data-theme', 'data-resolved-theme'],
    });
    return () => {
      observer.disconnect();
    };
  }, [mode, isDark]);

  const drawFrame = useCallback(
    (timeSec: number, nowMsOverride?: number) => {
      const canvas = canvasRef.current;
      if (!canvas) return;
      if (typeof navigator !== 'undefined' && navigator.userAgent.toLowerCase().includes('jsdom')) {
        return;
      }

      let ctx: CanvasRenderingContext2D | null = null;
      try {
        ctx = canvas.getContext('2d');
      } catch {
        ctx = null;
      }
      if (!ctx) return;

      const dpr = typeof window !== 'undefined' ? Math.max(1, Math.min(3, window.devicePixelRatio || 1)) : 1;
      const targetPx = Math.round(canvasSize * dpr);
      if (canvas.width !== targetPx || canvas.height !== targetPx) {
        canvas.width = targetPx;
        canvas.height = targetPx;
      }

      ctx.save();
      ctx.scale(dpr, dpr);
      ctx.clearRect(0, 0, canvasSize, canvasSize);

      const expectedKey = `${mode}:${isDark ? 'dark' : 'light'}`;
      if (!paletteRef.current || paletteKeyRef.current !== expectedKey) {
        paletteRef.current = readTokenPalette(canvas, mode, isDark);
        paletteKeyRef.current = expectedKey;
      }
      const palette = paletteRef.current;
      const cx = canvasSize / 2;
      const cy = canvasSize / 2;
      const baseRadius = size * 0.31;
      const focal = size * 1.55;
      const spring = springRef.current;

      // Update 2nd-order damped spring oscillator & voice energy
      const nowMs =
        nowMsOverride ?? (typeof performance !== 'undefined' ? performance.now() : Date.now());
      const dt =
        spring.lastTickMs > 0
          ? Math.min(0.05, Math.max(0.001, (nowMs - spring.lastTickMs) / 1000))
          : 0.016;
      spring.lastTickMs = nowMs;

      let rawVoice = 0;
      const propLevel = propAudioLevelRef.current;
      if (propLevel !== undefined && Number.isFinite(propLevel)) {
        rawVoice = Math.max(0, Math.min(1, propLevel));
      } else if (nowMs - spring.lastMicMs < 220) {
        rawVoice = Math.max(spring.targetLevel, spring.targetPeak * 0.85);
      }

      if (reducedMotion) {
        spring.voiceEnergy = rawVoice;
        spring.scaleDisp = rawVoice * 0.12;
        spring.scaleVel = 0;
      } else {
        const energyRate = rawVoice > spring.voiceEnergy ? 18 : 6.5;
        const energyAlpha = 1 - Math.exp(-dt * energyRate);
        spring.voiceEnergy += (rawVoice - spring.voiceEnergy) * energyAlpha;
        if (spring.voiceEnergy < 0.002 && rawVoice === 0) {
          spring.voiceEnergy = 0;
        }

        const targetDisp = Math.min(0.28, spring.voiceEnergy * 0.28);
        const stiffness = 190;
        const damping = 14;
        const accel = stiffness * (targetDisp - spring.scaleDisp) - damping * spring.scaleVel;
        spring.scaleVel += accel * dt;
        spring.scaleDisp += spring.scaleVel * dt;
        if (spring.scaleDisp < -0.06) spring.scaleDisp = -0.06;
        if (spring.scaleDisp > 0.32) spring.scaleDisp = 0.32;

        if (nowMs - spring.lastCrackleMs >= 50) {
          spring.lastCrackleMs = nowMs;
          spring.crackleEpoch = (spring.crackleEpoch + 1) | 0;
        }
      }

      const voiceEnergy = spring.voiceEnergy;
      const voiceScale = 1 + spring.scaleDisp;

      // Soft subtle inner depth glow (NO atom orbital rings!)
      const breathe =
        mode === 'active'
          ? 1 + 0.09 * Math.sin(timeSec * 3.0)
          : mode === 'error'
            ? 1 + 0.06 * Math.sin(timeSec * 4.2) * Math.exp(-0.25 * (timeSec % 2))
            : mode === 'ready'
              ? 1 + 0.04 * Math.sin(timeSec * 1.6)
              : 1;

      const maxHaloRadius = canvasSize / 2 - 2;
      const haloRadius = Math.min(
        maxHaloRadius,
        baseRadius * 1.38 * breathe * (1 + voiceEnergy * 0.2),
      );
      const haloAlpha = palette.haloAlpha * (1 + voiceEnergy * 1.15);
      const haloGrad = ctx.createRadialGradient(
        cx,
        cy,
        2,
        cx,
        cy,
        haloRadius,
      );
      haloGrad.addColorStop(0, rgba(palette.accentTint, haloAlpha));
      haloGrad.addColorStop(0.56, rgba(palette.mineralSecondary, haloAlpha * 0.42));
      haloGrad.addColorStop(1, rgba(palette.mineralPrimary, 0));
      ctx.fillStyle = haloGrad;
      ctx.beginPath();
      ctx.arc(cx, cy, haloRadius, 0, Math.PI * 2);
      ctx.fill();

      const baseRotSpeed =
        mode === 'active'
          ? 1.35
          : mode === 'error'
            ? 0.68
            : mode === 'ready'
              ? 0.52
              : 0.22;

      if (!reducedMotion) {
        spring.accumRotY += (baseRotSpeed + voiceEnergy * 1.45) * dt;
      }

      const rotY = reducedMotion ? timeSec * baseRotSpeed : spring.accumRotY;
      const rotX = 0.42 + Math.sin(timeSec * 0.45) * 0.16;
      const cosY = Math.cos(rotY);
      const sinY = Math.sin(rotY);
      const cosX = Math.cos(rotX);
      const sinX = Math.sin(rotX);

      // 3D-projected Fibonacci particle sphere constellation into pre-allocated buffer (zero per-frame GC)
      for (let idx = 0; idx < PARTICLE_COUNT; idx += 1) {
        const seed = PARTICLE_SEEDS[idx];
        const slot = PROJECTED_BUFFER[idx];
        if (!seed || !slot) continue;

        const swirlOffset =
          mode === 'active'
            ? timeSec * 1.05 + seed.ringSlot * 0.36
            : mode === 'ready'
              ? Math.sin(timeSec * 1.3 + seed.phase) * 0.14
              : 0;

        const effPhi = seed.phi;

        const effTheta = seed.theta + swirlOffset;
        const voiceJitter =
          !reducedMotion && voiceEnergy > 0.02
            ? 1 + voiceEnergy * 0.13 * Math.sin(timeSec * 14 + seed.phase * 3)
            : 1;
        const r =
          baseRadius *
          seed.radiusJitter *
          breathe *
          voiceScale *
          voiceJitter *
          (mode === 'error' ? 1 + 0.07 * Math.sin(timeSec * 6.5 + seed.phase) : 1);

        const x0 = r * Math.sin(effPhi) * Math.cos(effTheta);
        const y0 = r * Math.cos(effPhi);
        const z0 = r * Math.sin(effPhi) * Math.sin(effTheta);

        const x1 = x0 * cosY - z0 * sinY;
        const z1 = x0 * sinY + z0 * cosY;
        const y2 = y0 * cosX - z1 * sinX;
        const z2 = y0 * sinX + z1 * cosX;

        const persp = focal / Math.max(12, focal - z2);
        const depthNorm = (z2 + baseRadius * voiceScale) / (2 * baseRadius * voiceScale);

        slot.idx = idx;
        slot.sx = cx + x1 * persp;
        slot.sy = cy + y2 * persp;
        slot.z = z2;
        slot.depthNorm = depthNorm < 0 ? 0 : depthNorm > 1 ? 1 : depthNorm;
        slot.sizeWeight = seed.sizeWeight;
        slot.role = idx % 5 === 0 ? 0 : idx % 2 === 0 ? 1 : 2;
      }

      PROJECTED_BUFFER.sort(compareProjectedByZ);

      // Subtle mineral lattice connections on front hemisphere
      if (mode !== 'idle' && !reducedMotion) {
        ctx.lineWidth = 0.6;
        const maxDistSq = (baseRadius * voiceScale * 0.88) ** 2;
        for (let i = 0; i < PARTICLE_COUNT; i += 2) {
          const pA = PROJECTED_BUFFER[i];
          const pB = PROJECTED_BUFFER[(i + 5) % PARTICLE_COUNT];
          if (!pA || !pB) continue;
          if (pA.depthNorm > 0.48 && pB.depthNorm > 0.48) {
            const dx = pA.sx - pB.sx;
            const dy = pA.sy - pB.sy;
            if (dx * dx + dy * dy < maxDistSq) {
              ctx.strokeStyle = rgba(palette.mineralSecondary, 0.2 * Math.min(pA.depthNorm, pB.depthNorm));
              ctx.beginPath();
              ctx.moveTo(pA.sx, pA.sy);
              ctx.lineTo(pB.sx, pB.sy);
              ctx.stroke();
            }
          }
        }
      }

      // Electric lightning arcs between foreground particles when speaking (zero shadowBlur, pure 2-pass strokes)
      if (!reducedMotion && voiceEnergy > 0.12) {
        let fgCount = 0;
        for (let i = 0; i < PARTICLE_COUNT; i += 1) {
          const pt = PROJECTED_BUFFER[i];
          if (pt && pt.depthNorm > 0.55) {
            FOREGROUND_INDICES[fgCount] = i;
            fgCount += 1;
          }
        }

        if (fgCount >= 4) {
          const boltCount = Math.min(5, 2 + Math.floor(voiceEnergy * 3.8));
          const epoch = spring.crackleEpoch;
          const auraColor: RgbTuple = isDark ? [175, 225, 255] : [65, 138, 215];
          const coreColor: RgbTuple = isDark ? [248, 252, 255] : [230, 246, 255];
          const auraAlpha = Math.min(0.45, 0.26 * voiceEnergy);
          const coreAlpha = Math.min(0.95, 0.9 * voiceEnergy);
          const auraStroke = rgba(auraColor, auraAlpha);
          const coreStroke = rgba(coreColor, coreAlpha);

          ctx.lineCap = 'round';
          ctx.lineJoin = 'round';

          for (let b = 0; b < boltCount; b += 1) {
            const seedBase = epoch * 131 + b * 37;
            const startPick = Math.abs(Math.floor((hashSigned(seedBase) + 1) * 0.5 * fgCount)) % fgCount;
            const offsetPick = 1 + (Math.abs(Math.floor((hashSigned(seedBase + 3) + 1) * 0.5 * (fgCount - 1))) % (fgCount - 1));
            const endPick = (startPick + offsetPick) % fgCount;

            const idxA = FOREGROUND_INDICES[startPick] ?? 0;
            const idxB = FOREGROUND_INDICES[endPick] ?? 1;
            const pA = PROJECTED_BUFFER[idxA];
            const pB = PROJECTED_BUFFER[idxB];
            if (!pA || !pB) continue;

            const dx = pB.sx - pA.sx;
            const dy = pB.sy - pA.sy;
            const dist = Math.hypot(dx, dy);
            if (dist < baseRadius * 0.25 || dist > baseRadius * 1.85) continue;

            const nx = -dy / dist;
            const ny = dx / dist;
            const jagScale = dist * (0.14 + voiceEnergy * 0.14);

            // 6-segment (7-point) midpoint-displaced jagged polyline
            BOLT_X[0] = pA.sx;
            BOLT_Y[0] = pA.sy;
            BOLT_X[6] = pB.sx;
            BOLT_Y[6] = pB.sy;

            const midDisp = hashSigned(seedBase + 11) * jagScale;
            const midX = (pA.sx + pB.sx) * 0.5 + nx * midDisp;
            const midY = (pA.sy + pB.sy) * 0.5 + ny * midDisp;
            BOLT_X[3] = midX;
            BOLT_Y[3] = midY;

            const subScale = jagScale * 0.58;
            for (let s = 1; s <= 2; s += 1) {
              const t = s / 3;
              const d1 = hashSigned(seedBase + 20 + s) * subScale;
              BOLT_X[s] = pA.sx + (midX - pA.sx) * t + nx * d1;
              BOLT_Y[s] = pA.sy + (midY - pA.sy) * t + ny * d1;

              const d2 = hashSigned(seedBase + 30 + s) * subScale;
              BOLT_X[3 + s] = midX + (pB.sx - midX) * t + nx * d2;
              BOLT_Y[3 + s] = midY + (pB.sy - midY) * t + ny * d2;
            }

            // Pass 1: soft outer aura stroke
            ctx.strokeStyle = auraStroke;
            ctx.lineWidth = 3.0;
            strokePolyline(ctx, BOLT_X, BOLT_Y, 7);

            // Pass 2: razor-sharp bright silver-cyan/white core stroke
            ctx.strokeStyle = coreStroke;
            ctx.lineWidth = 1.1;
            strokePolyline(ctx, BOLT_X, BOLT_Y, 7);

            // Louder peaks: 1-2 fine forked micro-branches
            if (voiceEnergy > 0.45 && b < 2) {
              const forkAnchorIdx = b === 0 ? 2 : 4;
              const fx0 = BOLT_X[forkAnchorIdx] ?? midX;
              const fy0 = BOLT_Y[forkAnchorIdx] ?? midY;
              const forkAngle = Math.atan2(dy, dx) + (hashSigned(seedBase + 51) >= 0 ? 0.65 : -0.65);
              const forkLen = dist * (0.28 + Math.abs(hashSigned(seedBase + 53)) * 0.18);
              const fx3 = fx0 + Math.cos(forkAngle) * forkLen;
              const fy3 = fy0 + Math.sin(forkAngle) * forkLen;

              FORK_X[0] = fx0;
              FORK_Y[0] = fy0;
              FORK_X[3] = fx3;
              FORK_Y[3] = fy3;
              const fnx = -Math.sin(forkAngle);
              const fny = Math.cos(forkAngle);
              for (let k = 1; k <= 2; k += 1) {
                const ft = k / 3;
                const fd = hashSigned(seedBase + 60 + k) * forkLen * 0.22;
                FORK_X[k] = fx0 + (fx3 - fx0) * ft + fnx * fd;
                FORK_Y[k] = fy0 + (fy3 - fy0) * ft + fny * fd;
              }

              ctx.strokeStyle = auraStroke;
              ctx.lineWidth = 2.1;
              strokePolyline(ctx, FORK_X, FORK_Y, 4);

              ctx.strokeStyle = coreStroke;
              ctx.lineWidth = 0.85;
              strokePolyline(ctx, FORK_X, FORK_Y, 4);
            }
          }
        }
      }

      const particleGlowBoost = 1 + voiceEnergy * 0.32;
      for (let i = 0; i < PARTICLE_COUNT; i += 1) {
        const pt = PROJECTED_BUFFER[i];
        if (!pt) continue;
        const radius = (0.95 + pt.depthNorm * 1.4) * pt.sizeWeight * particleGlowBoost;
        const alpha = Math.min(1, palette.baseAlpha * (0.28 + pt.depthNorm * 0.72) * (1 + voiceEnergy * 0.25));
        const col =
          pt.role === 0
            ? palette.accentTint
            : pt.role === 1
              ? palette.mineralPrimary
              : palette.mineralSecondary;

        ctx.fillStyle = rgba(col, alpha);
        ctx.beginPath();
        ctx.arc(pt.sx, pt.sy, radius, 0, Math.PI * 2);
        ctx.fill();

        if (pt.depthNorm > 0.75 || (voiceEnergy > 0.25 && pt.depthNorm > 0.55)) {
          ctx.fillStyle = rgba([255, 255, 255], Math.min(0.85, (isDark ? 0.5 : 0.45) + voiceEnergy * 0.3));
          ctx.beginPath();
          ctx.arc(pt.sx, pt.sy, radius * 0.38, 0, Math.PI * 2);
          ctx.fill();
        }
      }

      ctx.restore();
    },
    [mode, size, canvasSize, isDark, reducedMotion],
  );

  useEffect(() => {
    drawFrame(0.85);

    if (reducedMotion) {
      return undefined;
    }

    let rafId = 0;
    let startMs: number | null = null;
    let cancelled = false;

    const loop = (nowMs: number) => {
      if (cancelled) return;
      if (
        (typeof document !== 'undefined' && document.visibilityState === 'hidden') ||
        !inViewRef.current
      ) {
        rafId = 0;
        return;
      }
      if (startMs === null) {
        startMs = nowMs;
      }
      const elapsedSec = (nowMs - startMs) / 1000;
      drawFrame(elapsedSec, nowMs);
      rafId = window.requestAnimationFrame(loop);
    };

    const startLoop = () => {
      if (cancelled || rafId !== 0) return;
      if (typeof document !== 'undefined' && document.visibilityState === 'hidden') return;
      if (!inViewRef.current) return;
      springRef.current.lastTickMs = 0;
      rafId = window.requestAnimationFrame(loop);
    };

    const stopLoop = () => {
      if (rafId) {
        window.cancelAnimationFrame(rafId);
        rafId = 0;
      }
    };

    const handleVisibilityChange = () => {
      if (document.visibilityState === 'hidden') {
        stopLoop();
      } else {
        startLoop();
      }
    };

    let intersectionObserver: IntersectionObserver | null = null;
    if (typeof IntersectionObserver !== 'undefined' && shellRef.current) {
      intersectionObserver = new IntersectionObserver((entries) => {
        const entry = entries[0];
        if (!entry) return;
        inViewRef.current = entry.isIntersecting;
        if (entry.isIntersecting) {
          startLoop();
        } else {
          stopLoop();
        }
      });
      intersectionObserver.observe(shellRef.current);
    }

    startLoop();
    if (typeof document !== 'undefined') {
      document.addEventListener('visibilitychange', handleVisibilityChange);
    }

    return () => {
      cancelled = true;
      stopLoop();
      intersectionObserver?.disconnect();
      if (typeof document !== 'undefined') {
        document.removeEventListener('visibilitychange', handleVisibilityChange);
      }
    };
  }, [drawFrame, reducedMotion]);

  return (
    <span
      ref={shellRef}
      className={['sen-orb-shell', `sen-orb-shell--${mode}`].join(' ')}
      style={{ width: size, height: size, overflow: 'visible' }}
      data-testid="ai-particle-orb"
      data-particle-mode={mode}
      data-animation-active={reducedMotion ? 'false' : 'true'}
    >
      <canvas
        ref={canvasRef}
        className="sen-orb-canvas"
        style={{
          position: 'absolute',
          left: -pad,
          top: -pad,
          width: canvasSize,
          height: canvasSize,
          pointerEvents: 'none',
        }}
        width={canvasSize}
        height={canvasSize}
        data-testid="ai-particle-orb-canvas"
        aria-hidden="true"
      />
    </span>
  );
}
