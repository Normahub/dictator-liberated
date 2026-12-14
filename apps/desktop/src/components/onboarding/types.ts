import type { SupportedLocale } from '@dictator-liberated/i18n';

export type OnboardingStep = 'step1' | 'step2' | 'step3' | 'step4' | 'step5' | 'revoked-mid-use';

export type PermissionStatus = 'granted' | 'denied' | 'pending' | 'stale' | 'optional';

export type PermissionTarget = 'microphone' | 'accessibility' | 'speech';

export type SpeechEngineId = 'auto' | 'os-streaming' | 'vm-whisper';

export type ShortcutMode = 'HoldOrDoubleTap' | 'Hold' | 'Tap' | 'DoubleTap';

export type ModifierSide = 'Left' | 'Either' | 'Right';

export interface ShortcutBinding {
  readonly key: string;
  readonly modifiers: readonly string[];
  readonly side: ModifierSide;
  readonly isModifierOnly: boolean;
}

export type PracticeHintKind =
  | 'idle'
  | 'hold-longer'
  | 'speak-louder'
  | 'listening'
  | 'typing'
  | 'success'
  | 'failed';

export interface LanguageOption {
  readonly code: string;
  readonly label: string;
  readonly detail: string;
}

export interface PermissionGuideOverlayProps {
  readonly visible: boolean;
  readonly targetPermission?: PermissionTarget;
  readonly granted?: boolean;
  readonly timeoutSeconds?: number;
  readonly onOpenOsSettings?: (target: PermissionTarget) => void;
  readonly onAutoDismiss?: () => void;
  readonly onClose?: () => void;
}

export interface ShortcutRecorderProps {
  readonly value: ShortcutBinding;
  readonly mode: ShortcutMode;
  readonly cancelKey?: string;
  readonly onChange: (binding: ShortcutBinding) => void;
  readonly onModeChange: (mode: ShortcutMode) => void;
  readonly onCancelKeyChange?: (key: string) => void;
  readonly showCancelKey?: boolean;
  readonly compact?: boolean;
}

export interface OnboardingAudioDevice {
  readonly uid: string;
  readonly name: string;
  readonly transport: string;
  readonly isDefault: boolean;
}

export interface OnboardingMicSample {
  readonly level: number;
  readonly peak: number;
  readonly dbfs: number;
  readonly speaking: boolean;
  readonly device: string;
}

export interface OnboardingShortcutStatus {
  readonly backend: 'system' | 'portal' | 'in_app';
  readonly active: boolean;
  readonly manualSnippet?: string;
  readonly detail: string;
}

export interface DictationOnboardingWizardProps {
  readonly step?: OnboardingStep;
  readonly defaultStep?: OnboardingStep;
  readonly onStepChange?: (step: OnboardingStep) => void;
  readonly locale?: SupportedLocale;
  readonly microphoneStatus?: PermissionStatus;
  readonly accessibilityStatus?: PermissionStatus;
  readonly speechPermissionStatus?: PermissionStatus;
  readonly showPermissionGuide?: boolean;
  readonly permissionGuideTimeoutSeconds?: number;
  readonly selectedEngine?: SpeechEngineId;
  readonly selectedLanguage?: string;
  readonly modelDownloadProgress?: number | null;
  readonly whisperInstalled?: boolean;
  readonly whisperError?: string | null;
  readonly whisperFailureAttempts?: number;
  readonly whisperInstalling?: boolean;
  readonly onRetryWhisper?: () => void;
  readonly vmReady?: boolean;
  readonly vmPhase?: string;
  readonly activeProviderLabel?: string | null;
  readonly shortcut?: ShortcutBinding;
  readonly shortcutMode?: ShortcutMode;
  readonly cancelKey?: string;
  readonly practiceHint?: PracticeHintKind;
  readonly practiceTranscript?: string;
  readonly audioDevices?: readonly OnboardingAudioDevice[];
  readonly selectedInputDeviceId?: string;
  readonly liveRecording?: boolean;
  readonly liveRmsLevel?: number;
  readonly livePeakLevel?: number;
  readonly liveStatusMessage?: string | null;
  readonly micTestActive?: boolean;
  readonly shortcutStatus?: OnboardingShortcutStatus | null;
  readonly interactiveFlow?: boolean;
  readonly autoAdvanceOnPermissions?: boolean;
  readonly onSelectInputDevice?: (deviceUid: string) => void;
  readonly onRefreshAudioDevices?: () => void;
  readonly onStartLiveMic?: () => void;
  readonly onStopLiveMic?: () => void;
  readonly subscribeMicLevel?: (handler: (sample: OnboardingMicSample) => void) => () => void;
  readonly onBindShortcut?: () => void;
  readonly onCopyManualSnippet?: (snippet: string) => void;
  readonly onStartVmAndWhisper?: () => void;
  readonly onOpenModelSettings?: () => void;
  readonly onGrantMicrophone?: () => void;
  readonly onGrantAccessibility?: () => void;
  readonly onOpenOsSettings?: (target: PermissionTarget) => void;
  readonly onRepairStalePermission?: () => void;
  readonly onSelectEngine?: (engine: SpeechEngineId) => void;
  readonly onSelectLanguage?: (languageCode: string) => void;
  readonly onInstallWhisper?: () => void;
  readonly onShortcutChange?: (binding: ShortcutBinding) => void;
  readonly onShortcutModeChange?: (mode: ShortcutMode) => void;
  readonly onCancelKeyChange?: (key: string) => void;
  readonly onPracticeTrigger?: () => void;
  readonly onDismiss?: () => void;
  readonly onFinish?: () => void;
}
