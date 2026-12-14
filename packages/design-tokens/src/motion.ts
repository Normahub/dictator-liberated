export type SpringPresetName = 'springSnappy' | 'springPanel' | 'springHud';

export interface SpringConfig {
  readonly name: SpringPresetName;
  readonly stiffness: number;
  readonly damping: number;
  readonly mass: number;
  readonly settleMs: number;
  readonly cssEasing: string;
  readonly reducedDurationMs: number;
  readonly reducedOpacityOnly: boolean;
  readonly animatedProperties: readonly ('transform' | 'opacity')[];
}

export interface ReducedMotionPolicy {
  readonly maxFadeDurationMs: 160;
  readonly instantSwapMs: 0;
  readonly allowScale: false;
  readonly allowTranslate: false;
  readonly allowContinuousMotion: false;
}

export const REDUCED_MOTION_POLICY: ReducedMotionPolicy = {
  maxFadeDurationMs: 160,
  instantSwapMs: 0,
  allowScale: false,
  allowTranslate: false,
  allowContinuousMotion: false,
} as const;

export const springSnappy: SpringConfig = {
  name: 'springSnappy',
  stiffness: 420,
  damping: 32,
  mass: 1,
  settleMs: 180,
  cssEasing: 'cubic-bezier(0.22, 1, 0.36, 1)',
  reducedDurationMs: 0,
  reducedOpacityOnly: true,
  animatedProperties: ['transform', 'opacity'],
} as const;

export const springPanel: SpringConfig = {
  name: 'springPanel',
  stiffness: 300,
  damping: 28,
  mass: 1,
  settleMs: 240,
  cssEasing: 'cubic-bezier(0.16, 1, 0.3, 1)',
  reducedDurationMs: 160,
  reducedOpacityOnly: true,
  animatedProperties: ['transform', 'opacity'],
} as const;

export const springHud: SpringConfig = {
  name: 'springHud',
  stiffness: 480,
  damping: 34,
  mass: 1,
  settleMs: 160,
  cssEasing: 'cubic-bezier(0.2, 0.9, 0.3, 1)',
  reducedDurationMs: 160,
  reducedOpacityOnly: true,
  animatedProperties: ['transform', 'opacity'],
} as const;

export const springs = {
  springSnappy,
  springPanel,
  springHud,
} as const;

export interface ResolvedMotionTransition {
  readonly durationMs: number;
  readonly easing: string;
  readonly properties: readonly ('transform' | 'opacity')[];
  readonly opacityOnly: boolean;
  readonly pressScale: number;
  readonly enterTranslatePx: number;
}

export function resolveMotionConfig(
  preset: SpringConfig,
  reducedMotion: boolean,
): ResolvedMotionTransition {
  if (reducedMotion) {
    return {
      durationMs: Math.min(preset.reducedDurationMs, REDUCED_MOTION_POLICY.maxFadeDurationMs),
      easing: preset.reducedDurationMs === 0 ? 'linear' : 'ease-out',
      properties: ['opacity'],
      opacityOnly: true,
      pressScale: 1,
      enterTranslatePx: 0,
    };
  }

  return {
    durationMs: preset.settleMs,
    easing: preset.cssEasing,
    properties: preset.animatedProperties,
    opacityOnly: false,
    pressScale: 0.98,
    enterTranslatePx: 8,
  };
}

/**
 * Evaluates a unit step response (0 -> 1) of a damped harmonic oscillator
 * at elapsed time `tMs`. Used for analytical spring sampling and WAAPI keyframes.
 */
export function sampleAnalyticalSpring(preset: SpringConfig, tMs: number): number {
  if (tMs <= 0) {
    return 0;
  }

  const t = tMs / 1000;
  const omega0 = Math.sqrt(preset.stiffness / preset.mass);
  const zeta = preset.damping / (2 * Math.sqrt(preset.stiffness * preset.mass));

  if (zeta < 1) {
    const omegaD = omega0 * Math.sqrt(1 - zeta * zeta);
    const decay = Math.exp(-zeta * omega0 * t);
    const cosTerm = Math.cos(omegaD * t);
    const sinTerm = ((zeta * omega0) / omegaD) * Math.sin(omegaD * t);
    return 1 - decay * (cosTerm + sinTerm);
  }

  if (Math.abs(zeta - 1) < 1e-6) {
    const decay = Math.exp(-omega0 * t);
    return 1 - decay * (1 + omega0 * t);
  }

  const sqrtTerm = Math.sqrt(zeta * zeta - 1);
  const r1 = -omega0 * (zeta - sqrtTerm);
  const r2 = -omega0 * (zeta + sqrtTerm);
  const c1 = r2 / (r2 - r1);
  const c2 = -r1 / (r2 - r1);
  return 1 - (c1 * Math.exp(r1 * t) + c2 * Math.exp(r2 * t));
}

export interface MotionKeyframe {
  readonly opacity: number;
  readonly transform?: string;
}

export function buildMotionKeyframes(
  preset: SpringConfig,
  reducedMotion: boolean,
  options?: {
    fromOpacity?: number;
    toOpacity?: number;
    fromTransform?: string;
    toTransform?: string;
  },
): {
  readonly keyframes: MotionKeyframe[];
  readonly durationMs: number;
  readonly easing: string;
} {
  const fromOpacity = options?.fromOpacity ?? 0;
  const toOpacity = options?.toOpacity ?? 1;

  if (reducedMotion) {
    const resolved = resolveMotionConfig(preset, true);
    return {
      keyframes: [{ opacity: fromOpacity }, { opacity: toOpacity }],
      durationMs: resolved.durationMs,
      easing: resolved.easing,
    };
  }

  const fromTransform = options?.fromTransform ?? 'translateY(8px) scale(0.98)';
  const toTransform = options?.toTransform ?? 'translateY(0px) scale(1)';

  return {
    keyframes: [
      { opacity: fromOpacity, transform: fromTransform },
      { opacity: toOpacity, transform: toTransform },
    ],
    durationMs: preset.settleMs,
    easing: preset.cssEasing,
  };
}
