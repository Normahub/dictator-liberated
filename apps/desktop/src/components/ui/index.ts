export * from './Icons';
export * from './ProviderIcon';
export * from './Primitives';
export * from './Overlays';
export * from './TipViewer';
export * from './ProviderAuthCelebration';
export * from './DownloadErrorBanner';

export function computeToastDurationMs(text: string): number {
  const ms = 4000 + Math.floor(text.length / 20) * 1000;
  return Math.max(4000, Math.min(12000, ms));
}
