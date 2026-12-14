export * from './motion.js';

export type ThemeMode = 'light' | 'dark' | 'system';
export type ResolvedTheme = 'light' | 'dark';

export interface SurfaceTokens {
  readonly canvas: string;
  readonly card: string;
  readonly well: string;
  readonly sidebar: string;
  readonly hairlineBorder: string;
  readonly strongBorder: string;
  readonly textPrimary: string;
  readonly textSecondary: string;
  readonly textMuted: string;
  readonly textOnAccent: string;
}

export interface SemanticAccentTokens {
  readonly primary: string;
  readonly primaryInk: string;
  readonly primaryHover: string;
  readonly primarySoft: string;
  readonly focusRing: string;
  readonly healthy: string;
  readonly healthySoft: string;
  readonly warning: string;
  readonly warningSoft: string;
  readonly destructive: string;
  readonly destructiveSoft: string;
}

export interface ThemePalette {
  readonly surfaces: SurfaceTokens;
  readonly accents: SemanticAccentTokens;
}

export const lightPalette: ThemePalette = {
  surfaces: {
    canvas: '#F7F7F7',
    card: '#FFFFFF',
    well: '#EBEBEB',
    sidebar: '#F2F2F2',
    hairlineBorder: '#E4E4E4',
    strongBorder: '#D4D4D4',
    textPrimary: '#141414',
    textSecondary: '#525252',
    textMuted: '#737373',
    textOnAccent: '#FFFFFF',
  },
  accents: {
    primary: '#161616',
    primaryInk: '#FFFFFF',
    primaryHover: '#2B2B2B',
    primarySoft: 'rgba(22, 22, 22, 0.08)',
    focusRing: 'rgba(20, 20, 20, 0.25)',
    healthy: '#1E7A56',
    healthySoft: 'rgba(30, 122, 86, 0.11)',
    warning: '#B45309',
    warningSoft: 'rgba(180, 83, 9, 0.11)',
    destructive: '#B83232',
    destructiveSoft: 'rgba(184, 50, 50, 0.11)',
  },
} as const;

export const darkPalette: ThemePalette = {
  surfaces: {
    canvas: '#0F0F0F',
    card: '#171717',
    well: '#202020',
    sidebar: '#121212',
    hairlineBorder: '#292929',
    strongBorder: '#3A3A3A',
    textPrimary: '#F5F5F5',
    textSecondary: '#A3A3A3',
    textMuted: '#7A7A7A',
    textOnAccent: '#121212',
  },
  accents: {
    primary: '#F2F2F2',
    primaryInk: '#121212',
    primaryHover: '#DCDCDC',
    primarySoft: 'rgba(242, 242, 242, 0.12)',
    focusRing: 'rgba(242, 242, 242, 0.28)',
    healthy: '#3AA77D',
    healthySoft: 'rgba(58, 167, 125, 0.15)',
    warning: '#D97706',
    warningSoft: 'rgba(217, 119, 6, 0.15)',
    destructive: '#D95C5C',
    destructiveSoft: 'rgba(217, 92, 92, 0.15)',
  },
} as const;

export const palettes: Record<ResolvedTheme, ThemePalette> = {
  light: lightPalette,
  dark: darkPalette,
} as const;

export const spacing = {
  baseUnit: 4,
  1: 4,
  2: 8,
  3: 12,
  4: 16,
  6: 24,
  8: 32,
} as const;

export const radii = {
  card: 12,
  control: 8,
  pill: 999,
} as const;

export const typography = {
  sans: '"Inter", "Segoe UI", "Ubuntu", "Cantarell", "Vazirmatn", system-ui, -apple-system, sans-serif',
  mono: '"JetBrains Mono", ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace',
} as const;

export const cssVarNames = {
  surfaceCanvas: '--surface-canvas',
  surfaceCard: '--surface-card',
  surfaceWell: '--surface-well',
  surfaceSidebar: '--surface-sidebar',
  borderHairline: '--border-hairline',
  borderStrong: '--border-strong',
  accentPrimary: '--accent-primary',
  accentPrimaryInk: '--accent-primary-ink',
  accentPrimaryFg: '--accent-primary-fg',
  accentHealthy: '--accent-healthy',
  accentWarning: '--accent-warning',
  accentDestructive: '--accent-destructive',
  focusRing: '--focus-ring',
  motionSnappyDuration: '--motion-snappy-duration',
  motionPanelDuration: '--motion-panel-duration',
  motionHudDuration: '--motion-hud-duration',
} as const;
