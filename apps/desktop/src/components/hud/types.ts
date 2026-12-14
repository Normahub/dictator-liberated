export type HudPhase =
  | 'hidden-armed'
  | 'listening'
  | 'transcribing'
  | 'cleanup'
  | 'insertion'
  | 'error-silence';

export type HudProcessingStyle = 'Flow' | 'Pulse' | 'Sweep';

export type HudPosition = 'top' | 'bottom' | 'caret';

export type HudSnapPosition =
  | 'top-left'
  | 'top-center'
  | 'top-right'
  | 'center-left'
  | 'center'
  | 'center-right'
  | 'bottom-left'
  | 'bottom-center'
  | 'bottom-right';

export type HudNoticeKind = 'copy-only' | 'focus-moved' | 'secure-field' | 'vm-desktop';

export interface CaretCoordinates {
  readonly x: number;
  readonly y: number;
}

export interface AudioWaveformBarsProps {
  readonly active: boolean;
  readonly rmsLevel?: number;
  readonly peakLevel?: number;
  readonly speaking?: boolean;
  readonly autoLevel?: boolean;
  readonly barCount?: number;
  readonly label?: string;
}

export interface LiveTranscriptPillProps {
  readonly committedText: string;
  readonly volatileText?: string;
  readonly live?: boolean;
  readonly rtl?: boolean;
  readonly locale?: string;
  readonly ltrTokens?: readonly string[];
  readonly maxWidthPx?: number;
}

export interface HudNoticeBannerProps {
  readonly mode: 'insertion' | 'error-silence';
  readonly noticeKind?: HudNoticeKind | null;
  readonly noticeDetail?: string;
  readonly errorMessage?: string;
  readonly durationMs?: number;
  readonly onDismiss?: () => void;
}

export interface FloatingDictationHudProps {
  readonly phase: HudPhase;
  readonly processingStyle?: HudProcessingStyle;
  readonly position?: HudPosition;
  readonly snapPosition?: HudSnapPosition;
  readonly caretCoords?: CaretCoordinates | null;
  readonly rmsLevel?: number;
  readonly peakLevel?: number;
  readonly autoLevel?: boolean;
  readonly committedText?: string;
  readonly volatileText?: string;
  readonly locale?: string;
  readonly rtl?: boolean;
  readonly ltrTokens?: readonly string[];
  readonly lockedLocale?: string;
  readonly engineLabel?: string;
  readonly handsFreeLocked?: boolean;
  readonly noticeKind?: HudNoticeKind | null;
  readonly noticeDetail?: string;
  readonly errorMessage?: string;
  readonly onNoticeDismiss?: () => void;
  readonly onErrorHoldComplete?: () => void;
  readonly inline?: boolean;
  readonly className?: string;
}
