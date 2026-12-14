import {
  Suspense,
  createContext,
  lazy,
  useCallback,
  useContext,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent,
  type ReactNode,
} from 'react';
import { flushSync } from 'react-dom';
import { invoke } from '@tauri-apps/api/core';
import {
  LOCALE_METADATA,
  SUPPORTED_LOCALES,
  createTranslator,
  getDirection,
  isRtlLocale,
  normalizeLocale,
  type SupportedLocale,
  type TextDirection,
  type Translator,
} from '@dictator-liberated/i18n';
import type { ThemeMode } from '@dictator-liberated/design-tokens';
import type {
  AnyScreenStateId,
  AppSnapshot,
  MicLevelSample,
  ReplyToastPayload,
  RuntimeConfirmRequest,
  ScreenId,
  DictatorLiberatedBridge,
  ToastMessage,
  VmPhase,
} from './bridge/types';
import {
  BridgeProvider,
  SCREEN_STATE_INVENTORY,
  isTauriRuntime,
  useBridge,
} from './bridge';
import type { ShortcutBinding, PermissionTarget } from './components/onboarding';
import type { HudPhase, HudPosition, HudProcessingStyle } from './components/hud';
import type { ParticleOrbMode } from './screens/s02_home/AiParticleOrb';
import { WorkspaceSetupPill } from './components/ui/WorkspaceSetupPill';
import {
  extractWorkspaceErrorFromSnapshot,
  isComponentStrictlyInstalled,
} from './utils/downloadErrors';
import {
  isDocumentHidden,
  isWindowBackgrounded,
  isWindowHidden,
  resetWindowVisibilityState,
  setBrowserWindowFocused,
  setTauriWindowVisibility,
} from './utils/windowVisibility';
import './screens/s01_s08_styles.css';
import './screens/s09_s15_styles.css';
import {
  AnchoredMenuPortal,
  Badge,
  Button,
  Card,
  ChatBubbleIcon,
  CheckIcon,
  ChevronDownIcon,
  ChevronLeftIcon,
  ChevronRightIcon,
  CloseXIcon,
  ComputerVmIcon,
  ProviderAuthCelebration,
  ConfirmDialog,
  FlowBranchIcon,
  GlobeIcon,
  HomeNavIcon,
  HostDesktopIcon,
  KeyVaultIcon,
  Keycap,
  MemoryBrainIcon,
  MenuIcon,
  MicIcon,
  ModalLayersIcon,
  MoonIcon,
  PluginPuzzleIcon,
  SearchIcon,
  SparkleCpuIcon,
  SunIcon,
  TelegramPaperPlaneIcon,
  ToastBanner,
  TrayStackIcon,
  UpdatesDownloadIcon,
  WaveformIcon,
  type SelectMenuOption,
} from './components/ui';
import { MotionProvider, ThemeProvider, useMotion, useTheme } from './theme';

const FloatingDictationHud = lazy(() =>
  import('./components/hud').then((m) => ({ default: m.FloatingDictationHud })),
);
const PermissionGuideOverlay = lazy(() =>
  import('./components/onboarding').then((m) => ({ default: m.PermissionGuideOverlay })),
);
const OobeFlow = lazy(() =>
  import('./components/oobe').then((m) => ({ default: m.OobeFlow })),
);
const TelegramLinkCelebration = lazy(() =>
  import('./components/mtproto').then((m) => ({ default: m.TelegramLinkCelebration })),
);
const AiParticleOrb = lazy(() =>
  import('./screens/s02_home/AiParticleOrb').then((m) => ({ default: m.AiParticleOrb })),
);
const VmVncViewport = lazy(() =>
  import('./components/vnc/VmVncViewport').then((m) => ({ default: m.VmVncViewport })),
);

const TrayPopoverScreen = lazy(() =>
  import('./screens/s01_tray').then((m) => ({ default: m.TrayPopoverScreen })),
);
const HomeSetupScreen = lazy(() =>
  import('./screens/s02_home').then((m) => ({ default: m.HomeSetupScreen })),
);
const DictationSettingsScreen = lazy(() =>
  import('./screens/s03_dictation').then((m) => ({ default: m.DictationSettingsScreen })),
);
const DictationOnboardingScreen = lazy(() =>
  import('./screens/s04_onboarding_screen').then((m) => ({ default: m.DictationOnboardingScreen })),
);
const FloatingHudScreen = lazy(() =>
  import('./screens/s05_hud_screen').then((m) => ({ default: m.FloatingHudScreen })),
);
const ModelProviderScreen = lazy(() =>
  import('./screens/s06_models').then((m) => ({ default: m.ModelProviderScreen })),
);
const ComputerStorageScreen = lazy(() =>
  import('./screens/s07_computer').then((m) => ({ default: m.ComputerStorageScreen })),
);
const PluginsCatalogScreen = lazy(() =>
  import('./screens/s08_plugins').then((m) => ({ default: m.PluginsCatalogScreen })),
);
const MemoryKnowledgeScreen = lazy(() =>
  import('./screens/s09_memory').then((m) => ({ default: m.MemoryKnowledgeScreen })),
);
const MessagingPermissionsScreen = lazy(() =>
  import('./screens/s10_messaging').then((m) => ({ default: m.MessagingPermissionsScreen })),
);
const HostDesktopPermissionsScreen = lazy(() =>
  import('./screens/s11_host_desktop').then((m) => ({ default: m.HostDesktopPermissionsScreen })),
);
const SecretsVaultScreen = lazy(() =>
  import('./screens/s12_secrets').then((m) => ({ default: m.SecretsVaultScreen })),
);
const UpdatesDiagnosticsScreen = lazy(() =>
  import('./screens/s13_updates').then((m) => ({ default: m.UpdatesDiagnosticsScreen })),
);
const RuntimeModalsScreen = lazy(() =>
  import('./screens/s14_modals').then((m) => ({ default: m.RuntimeModalsScreen })),
);
const EndToEndFlowsScreen = lazy(() =>
  import('./screens/s15_flows').then((m) => ({ default: m.EndToEndFlowsScreen })),
);
const ChatScreen = lazy(() =>
  import('./screens/s16_chat').then((m) => ({ default: m.ChatScreen })),
);

/* ============================================================================
 * 1. Types & Multi-Window / Deep-Link Routing
 * ============================================================================ */

export type DesktopWindowMode =
  | 'main'
  | 'tray_popover'
  | 'dictation_hud'
  | 'permission_guide'
  | 'confirm_overlay'
  | 'reply_toast'
  | 'vm_detached';

type NavGroupId = 'primary' | 'permissions' | 'other' | 'agent' | 'architecture';

interface NavScreenEntry {
  readonly id: ScreenId;
  readonly group: NavGroupId;
  readonly layer: string;
  readonly titleKey:
    | 'nav.screen.tray'
    | 'nav.screen.home'
    | 'nav.screen.chat'
    | 'nav.screen.dictation'
    | 'nav.screen.onboarding'
    | 'nav.screen.hud'
    | 'nav.screen.model'
    | 'nav.screen.computer'
    | 'nav.screen.plugins'
    | 'nav.screen.memory'
    | 'nav.screen.messaging'
    | 'nav.screen.hostDesktop'
    | 'nav.screen.secrets'
    | 'nav.screen.updates'
    | 'nav.screen.modals'
    | 'nav.screen.flows';
  readonly keywords: readonly string[];
  readonly renderIcon: () => ReactNode;
}

const NAV_GROUPS: readonly {
  readonly id: NavGroupId;
  readonly labelKey:
    | 'nav.group.primary'
    | 'nav.group.permissions'
    | 'nav.group.other'
    | 'nav.group.agent'
    | 'nav.group.architecture';
}[] = [
  { id: 'primary', labelKey: 'nav.group.primary' },
  { id: 'permissions', labelKey: 'nav.group.permissions' },
  { id: 'other', labelKey: 'nav.group.other' },
  { id: 'agent', labelKey: 'nav.group.agent' },
  { id: 'architecture', labelKey: 'nav.group.architecture' },
];

const DEBUG_ONLY_SCREENS: ReadonlySet<ScreenId> = new Set<ScreenId>([
  'screen-tray',
  'screen-onboarding',
  'screen-hud',
  'screen-modals',
  'screen-flows',
]);

const NAV_SCREENS: readonly NavScreenEntry[] = [
  {
    id: 'screen-home',
    group: 'primary',
    layer: 'Screen_MainSettingsHome',
    titleKey: 'nav.screen.home',
    keywords: ['setup', 'onboarding', 'presence', 'tips', 'incidents'],
    renderIcon: () => <HomeNavIcon size={15} />,
  },
  {
    id: 'screen-chat',
    group: 'primary',
    layer: 'Screen_Chat',
    titleKey: 'nav.screen.chat',
    keywords: ['chat', 'assistant', 'conversation', 'messages', 'ai', 'prompt'],
    renderIcon: () => <ChatBubbleIcon size={15} />,
  },
  {
    id: 'screen-messaging',
    group: 'primary',
    layer: 'Screen_MessagingPermissions',
    titleKey: 'nav.screen.messaging',
    keywords: ['telegram', 'botfather', 'mtproto', 'qr', 'phone', 'pairing', 'tamper', 'seal', 'policy', '409', 'webhook'],
    renderIcon: () => <TelegramPaperPlaneIcon size={15} />,
  },
  {
    id: 'screen-dictation',
    group: 'primary',
    layer: 'Screen_DictationSettings',
    titleKey: 'nav.screen.dictation',
    keywords: ['microphone', 'voice', 'shortcut', 'whisper', 'cleanup', 'bluetooth', 'hud', 'language'],
    renderIcon: () => <MicIcon size={15} />,
  },
  {
    id: 'screen-model',
    group: 'primary',
    layer: 'Screen_ModelProviderSettings',
    titleKey: 'nav.screen.model',
    keywords: [
      'ai',
      'provider',
      'norma',
      'openrouter',
      'oauth',
      'ollama',
      'lmstudio',
      'api key',
      'quota',
      'eval',
      'reasoning',
      'SOUL.md',
      'USER.md',
      'MEMORY.md',
      'agent profile',
    ],
    renderIcon: () => <SparkleCpuIcon size={15} />,
  },
  {
    id: 'screen-computer',
    group: 'primary',
    layer: 'Screen_ComputerStorageDesktop',
    titleKey: 'nav.screen.computer',
    keywords: ['vm', 'qemu', 'kvm', 'storage', 'migration', 'snapshot', 'vnc', 'takeover', 'console', 'activity', 'cpu', 'ram'],
    renderIcon: () => <ComputerVmIcon size={15} />,
  },
  {
    id: 'screen-plugins',
    group: 'primary',
    layer: 'Screen_PluginsCatalog',
    titleKey: 'nav.screen.plugins',
    keywords: ['mcp', 'integrations', 'connectors', 'claude code', 'addons', 'gmail', 'github', 'phone', 'backoff'],
    renderIcon: () => <PluginPuzzleIcon size={15} />,
  },
  {
    id: 'screen-memory',
    group: 'primary',
    layer: 'Screen_MemoryKnowledge',
    titleKey: 'nav.screen.memory',
    keywords: ['deep memory', 'pgvector', 'facts', 'lessons', 'shortcuts', 'reflection', 'recall', 'privacy'],
    renderIcon: () => <MemoryBrainIcon size={15} />,
  },
  {
    id: 'screen-host-desktop',
    group: 'permissions',
    layer: 'Screen_HostDesktopPermissions',
    titleKey: 'nav.screen.hostDesktop',
    keywords: ['accessibility', 'scripts', 'pim', 'calendars', 'contacts', 'remembered'],
    renderIcon: () => <HostDesktopIcon size={15} />,
  },
  {
    id: 'screen-secrets',
    group: 'permissions',
    layer: 'Screen_SecretsVault',
    titleKey: 'nav.screen.secrets',
    keywords: ['vault', 'libsecret', 'dpapi', 'credentials', 'tokens', 'vm export'],
    renderIcon: () => <KeyVaultIcon size={15} />,
  },
  {
    id: 'screen-updates',
    group: 'other',
    layer: 'Screen_UpdatesDiagnostics',
    titleKey: 'nav.screen.updates',
    keywords: ['ed25519', 'appcast', 'hermes', 'rollback', 'diagnostics', 'about', 'nightly'],
    renderIcon: () => <UpdatesDownloadIcon size={15} />,
  },
  {
    id: 'screen-tray',
    group: 'other',
    layer: 'Screen_SystemTrayPopover',
    titleKey: 'nav.screen.tray',
    keywords: ['popover', 'status', 'attention', 'tray', 'quick actions', 'requests'],
    renderIcon: () => <TrayStackIcon size={15} />,
  },
  {
    id: 'screen-onboarding',
    group: 'agent',
    layer: 'Screen_DictationOnboarding',
    titleKey: 'nav.screen.onboarding',
    keywords: ['wizard', 'microphone', 'accessibility', 'permission guide', 'practice', 'revoked'],
    renderIcon: () => <MicIcon size={15} />,
  },
  {
    id: 'screen-hud',
    group: 'agent',
    layer: 'Screen_FloatingDictationHUD',
    titleKey: 'nav.screen.hud',
    keywords: ['floating', 'pill', 'waveform', 'transcript', 'flow', 'pulse', 'sweep', 'cleanup', 'rtl'],
    renderIcon: () => <WaveformIcon size={15} />,
  },
  {
    id: 'screen-modals',
    group: 'architecture',
    layer: 'Screen_RuntimeModals',
    titleKey: 'nav.screen.modals',
    keywords: ['confirm', 'dual-channel', 'picker', 'setup lab', 'doctor', 'oauth', 'about'],
    renderIcon: () => <ModalLayersIcon size={15} />,
  },
  {
    id: 'screen-flows',
    group: 'architecture',
    layer: 'Screen_EndToEndFlows',
    titleKey: 'nav.screen.flows',
    keywords: ['journey', 'state machine', 'flow', 'pairing', 'approval', 'migration', 'addon'],
    renderIcon: () => <FlowBranchIcon size={15} />,
  },
];

const SCREEN_ALIAS_MAP: Record<string, ScreenId> = {
  tray: 'screen-tray',
  'screen-tray': 'screen-tray',
  s01_tray: 'screen-tray',
  home: 'screen-home',
  'screen-home': 'screen-home',
  s02_home: 'screen-home',
  dictation: 'screen-dictation',
  'screen-dictation': 'screen-dictation',
  s03_dictation: 'screen-dictation',
  onboarding: 'screen-onboarding',
  'screen-onboarding': 'screen-onboarding',
  s04_onboarding_screen: 'screen-onboarding',
  hud: 'screen-hud',
  'screen-hud': 'screen-hud',
  s05_hud_screen: 'screen-hud',
  model: 'screen-model',
  models: 'screen-model',
  'screen-model': 'screen-model',
  s06_models: 'screen-model',
  computer: 'screen-computer',
  vm: 'screen-computer',
  'screen-computer': 'screen-computer',
  s07_computer: 'screen-computer',
  plugins: 'screen-plugins',
  'screen-plugins': 'screen-plugins',
  s08_plugins: 'screen-plugins',
  memory: 'screen-memory',
  'screen-memory': 'screen-memory',
  s09_memory: 'screen-memory',
  messaging: 'screen-messaging',
  telegram: 'screen-messaging',
  'screen-messaging': 'screen-messaging',
  s10_messaging: 'screen-messaging',
  'host-desktop': 'screen-host-desktop',
  hostdesktop: 'screen-host-desktop',
  'screen-host-desktop': 'screen-host-desktop',
  s11_host_desktop: 'screen-host-desktop',
  secrets: 'screen-secrets',
  vault: 'screen-secrets',
  'screen-secrets': 'screen-secrets',
  s12_secrets: 'screen-secrets',
  updates: 'screen-updates',
  diagnostics: 'screen-updates',
  'screen-updates': 'screen-updates',
  s13_updates: 'screen-updates',
  modals: 'screen-modals',
  lab: 'screen-modals',
  doctor: 'screen-modals',
  'screen-modals': 'screen-modals',
  s14_modals: 'screen-modals',
  flows: 'screen-flows',
  'screen-flows': 'screen-flows',
  s15_flows: 'screen-flows',
  chat: 'screen-chat',
  'screen-chat': 'screen-chat',
  s16_chat: 'screen-chat',
};

const MAX_HISTORY_ENTRIES = 20;

interface NavHistoryEntry {
  readonly screen: ScreenId;
  readonly state: AnyScreenStateId;
}

interface ParsedLocationRoute {
  readonly windowMode: DesktopWindowMode;
  readonly screen?: ScreenId;
  readonly state?: AnyScreenStateId;
  readonly permissionTarget?: PermissionTarget;
  readonly locale?: SupportedLocale;
}

function resolveScreenId(raw: string | null | undefined): ScreenId | undefined {
  if (!raw) return undefined;
  const normalized = raw.trim().toLowerCase();
  return SCREEN_ALIAS_MAP[normalized];
}

function resolveValidState<K extends ScreenId>(
  screenId: K,
  rawState: string | null | undefined,
): ScreenStateMapValue<K> | undefined {
  if (!rawState) return undefined;
  const candidates = SCREEN_STATE_INVENTORY[screenId] as readonly string[];
  return candidates.includes(rawState) ? (rawState as ScreenStateMapValue<K>) : undefined;
}

type ScreenStateMapValue<K extends ScreenId> = (typeof SCREEN_STATE_INVENTORY)[K][number];

function parseLocationRoute(searchStr?: string, hashStr?: string): ParsedLocationRoute {
  const search = searchStr ?? (typeof window !== 'undefined' ? window.location.search : '');
  const hash = hashStr ?? (typeof window !== 'undefined' ? window.location.hash : '');

  const searchParams = new URLSearchParams(search);
  let hashParams = new URLSearchParams();
  let hashPathScreen: ScreenId | undefined;
  let hashPathState: string | undefined;

  if (hash) {
    const cleanHash = hash.startsWith('#') ? hash.slice(1) : hash;
    if (cleanHash.includes('=')) {
      const idx = cleanHash.indexOf('?');
      hashParams = new URLSearchParams(idx >= 0 ? cleanHash.slice(idx + 1) : cleanHash.replace(/^\//, ''));
    } else if (cleanHash.startsWith('/')) {
      const parts = cleanHash.slice(1).split('/').filter(Boolean);
      hashPathScreen = resolveScreenId(parts[0]);
      hashPathState = parts[1];
    } else {
      hashPathScreen = resolveScreenId(cleanHash);
    }
  }

  const rawWin = searchParams.get('window') ?? hashParams.get('window');
  const windowMode: DesktopWindowMode =
    rawWin === 'tray_popover' ||
    rawWin === 'dictation_hud' ||
    rawWin === 'permission_guide' ||
    rawWin === 'confirm_overlay' ||
    rawWin === 'reply_toast' ||
    rawWin === 'vm_detached'
      ? rawWin
      : 'main';

  const deeplink = (searchParams.get('deeplink') ?? hashParams.get('deeplink') ?? '').trim();
  let screen =
    resolveScreenId(searchParams.get('screen') ?? hashParams.get('screen')) ?? hashPathScreen;
  const rawState = searchParams.get('state') ?? hashParams.get('state') ?? hashPathState;
  let state: AnyScreenStateId | undefined = screen
    ? resolveValidState(screen, rawState)
    : windowMode === 'dictation_hud'
      ? resolveValidState('screen-hud', rawState)
      : undefined;

  if (!screen && deeplink) {
    const lower = deeplink.toLowerCase();
    if (lower === 'connect') {
      screen = 'screen-messaging';
      state = 'bot-pairing';
    } else if (lower === 'start') {
      screen = 'screen-home';
      state = 'step2-pairing';
    } else if (lower.startsWith('open ') || lower.startsWith('preview ')) {
      const target = lower.replace(/^(open|preview)\s+/, '').trim();
      const [sec, st] = target.split(':');
      screen = resolveScreenId(sec);
      if (screen) {
        state = resolveValidState(screen, st);
      }
    } else if (lower.startsWith('install ')) {
      screen = 'screen-plugins';
      state = 'install-progress';
    }
  }

  const rawTarget = searchParams.get('target') ?? hashParams.get('target');
  const permissionTarget: PermissionTarget | undefined =
    rawTarget === 'microphone' || rawTarget === 'accessibility' || rawTarget === 'speech'
      ? rawTarget
      : undefined;

  const rawLocale = searchParams.get('locale') ?? hashParams.get('locale');
  const locale = rawLocale ? normalizeLocale(rawLocale) : undefined;

  return { windowMode, screen, state, permissionTarget, locale };
}

/* ============================================================================
 * 2. I18n Context & Provider (Synced with AppSnapshot Locale)
 * ============================================================================ */

export interface I18nContextValue {
  readonly locale: SupportedLocale;
  readonly direction: TextDirection;
  readonly isRtl: boolean;
  readonly tr: Translator;
  setLocale: (locale: SupportedLocale) => void;
}

const I18nContext = createContext<I18nContextValue | null>(null);

export interface I18nProviderProps {
  readonly children: ReactNode;
  readonly defaultLocale?: SupportedLocale;
}

export function I18nProvider({ children, defaultLocale = 'en' }: I18nProviderProps) {
  const [locale, setLocaleState] = useState<SupportedLocale>(() => normalizeLocale(defaultLocale));

  const setLocale = useCallback((next: SupportedLocale) => {
    setLocaleState(normalizeLocale(next));
  }, []);

  const tr = useMemo(() => createTranslator(locale), [locale]);
  const direction = getDirection(locale);
  const isRtl = isRtlLocale(locale);

  useLayoutEffect(() => {
    if (typeof document !== 'undefined') {
      document.documentElement.setAttribute('dir', direction);
      document.documentElement.setAttribute('lang', locale);
    }
  }, [direction, locale]);

  const value = useMemo<I18nContextValue>(
    () => ({
      locale,
      direction,
      isRtl,
      tr,
      setLocale,
    }),
    [locale, direction, isRtl, tr, setLocale],
  );

  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

function useI18nSafe(): I18nContextValue {
  const ctx = useContext(I18nContext);
  if (!ctx) {
    throw new Error('useI18n must be used within an I18nProvider');
  }
  return ctx;
}

/* ============================================================================
 * 3. Helpers: Search Highlighting & Bridge Visibility Hook
 * ============================================================================ */

function resolveNavTitle(titleKey: NavScreenEntry['titleKey'], tr: Translator): string {
  const translated = (tr.t as (key: string) => string)(titleKey);
  if (translated !== titleKey) return translated;
  if (titleKey === 'nav.screen.chat') return 'Chat';
  return translated;
}

function formatVmPhaseLabel(phase: VmPhase, tr: Translator): string {
  switch (phase) {
    case 'NotProvisioned':
      return tr.t('vm.phase.notProvisioned');
    case 'Stopped':
      return tr.t('vm.phase.stopped');
    case 'Provisioning':
      return tr.t('vm.phase.provisioning');
    case 'InstallingPlugin':
      return tr.t('vm.phase.installingPlugin');
    case 'Starting':
      return tr.t('vm.phase.starting');
    case 'Ready':
      return tr.t('vm.phase.ready');
    case 'Failed':
      return tr.t('vm.phase.failed');
  }
}

function normalizeShortcutKey(key: string): string {
  if (key === ' ') return 'Space';
  if (key === 'Control') return 'Ctrl';
  if (key === 'Meta' || key === 'OS') return 'Super';
  if (key === 'Escape') return 'Escape';
  if (key.length === 1) return key.toUpperCase();
  return key;
}

function isFunctionShortcutKey(key: string): boolean {
  return /^F([1-9]|1[0-9]|20)$/.test(key);
}

function matchesShortcutBinding(evt: globalThis.KeyboardEvent, binding: ShortcutBinding): boolean {
  const evtKey = normalizeShortcutKey(evt.key);
  if (evtKey !== binding.key) return false;

  if (binding.isModifierOnly) {
    if (binding.side === 'Left' && evt.location !== 1) return false;
    if (binding.side === 'Right' && evt.location !== 2) return false;
    if (binding.key !== 'Ctrl' && evt.ctrlKey) return false;
    if (binding.key !== 'Alt' && evt.altKey) return false;
    if (binding.key !== 'Shift' && evt.shiftKey) return false;
    if (binding.key !== 'Super' && evt.metaKey) return false;
    return true;
  }

  const needCtrl = binding.modifiers.includes('Ctrl');
  const needAlt = binding.modifiers.includes('Alt');
  const needShift = binding.modifiers.includes('Shift');
  const needSuper = binding.modifiers.includes('Super');
  return (
    evt.ctrlKey === needCtrl &&
    evt.altKey === needAlt &&
    evt.shiftKey === needShift &&
    evt.metaKey === needSuper
  );
}

interface BridgeWithVisibility {
  setWindowVisibility?: (visible: boolean, occluded?: boolean) => Promise<unknown>;
  startLiveDictation?: (deviceUid?: string | null, insertText?: boolean) => Promise<unknown>;
  stopLiveDictation?: (insertText?: boolean) => Promise<unknown>;
  cancelLiveDictation?: () => Promise<unknown>;
  onMicLevel?: (listener: (sample: MicLevelSample) => void) => () => void;
}

function notifyWindowVisibility(bridge: DictatorLiberatedBridge, visible: boolean): void {
  const bridgeExt = bridge as unknown as BridgeWithVisibility;
  if (typeof bridgeExt.setWindowVisibility === 'function') {
    void Promise.resolve(bridgeExt.setWindowVisibility(visible, false)).catch(() => undefined);
  }
  if (bridge.mode === 'tauri' && isTauriRuntime()) {
    void invoke('set_window_visibility', { visible, occluded: false }).catch(() => undefined);
  }
}

function renderHighlightedText(text: string, tokens: readonly string[]): ReactNode {
  if (tokens.length === 0) return text;
  const escaped = tokens
    .map((t) => t.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'))
    .filter(Boolean);
  if (escaped.length === 0) return text;

  const regex = new RegExp(`(${escaped.join('|')})`, 'gi');
  const parts = text.split(regex);
  return parts.map((part, idx) => {
    const matched = tokens.some((tok) => part.toLowerCase() === tok.toLowerCase());
    if (matched) {
      return (
        <mark key={`${part}-${idx}`} className="sen-search-highlight">
          {part}
        </mark>
      );
    }
    return <span key={`${part}-${idx}`}>{part}</span>;
  });
}

function renderActiveScreen(
  screenId: ScreenId,
  chatApprovalProps?: {
    readonly pendingConfirmation: RuntimeConfirmRequest | null;
    readonly onApproveConfirmation: (remember: boolean) => void;
    readonly onDeclineConfirmation: () => void;
    readonly pendingOpenConversationId?: string | null;
    readonly onConsumePendingConversation?: () => void;
  },
): ReactNode {
  switch (screenId) {
    case 'screen-tray':
      return <TrayPopoverScreen />;
    case 'screen-home':
      return <HomeSetupScreen />;
    case 'screen-dictation':
      return <DictationSettingsScreen />;
    case 'screen-onboarding':
      return <DictationOnboardingScreen />;
    case 'screen-hud':
      return <FloatingHudScreen />;
    case 'screen-model':
      return <ModelProviderScreen />;
    case 'screen-computer':
      return <ComputerStorageScreen />;
    case 'screen-plugins':
      return <PluginsCatalogScreen />;
    case 'screen-memory':
      return <MemoryKnowledgeScreen />;
    case 'screen-messaging':
      return <MessagingPermissionsScreen />;
    case 'screen-host-desktop':
      return <HostDesktopPermissionsScreen />;
    case 'screen-secrets':
      return <SecretsVaultScreen />;
    case 'screen-updates':
      return <UpdatesDiagnosticsScreen />;
    case 'screen-modals':
      return <RuntimeModalsScreen />;
    case 'screen-flows':
      return <EndToEndFlowsScreen />;
    case 'screen-chat':
      return (
        <ChatScreen
          pendingConfirmation={chatApprovalProps?.pendingConfirmation ?? null}
          onApproveConfirmation={chatApprovalProps?.onApproveConfirmation}
          onDeclineConfirmation={chatApprovalProps?.onDeclineConfirmation}
          pendingOpenConversationId={chatApprovalProps?.pendingOpenConversationId ?? null}
          onConsumePendingConversation={chatApprovalProps?.onConsumePendingConversation}
        />
      );
  }
}

/* ============================================================================
 * 4. Dedicated Window Mode Views
 * ============================================================================ */

function getDesktopWsBridgeUrl(vm: {
  readonly phase: VmPhase;
  readonly desktopWsBridgeUrl?: string | null;
}): string | null {
  return vm.desktopWsBridgeUrl ?? null;
}

function invokeAttachDesktopViewport(bridge: {
  readonly mode: string;
  readonly attachDesktopViewport?: () => Promise<AppSnapshot>;
}): Promise<AppSnapshot> | null {
  if (typeof bridge.attachDesktopViewport === 'function') {
    return bridge.attachDesktopViewport();
  }
  return null;
}

function DetachedVmWindowView() {
  const { snapshot, runAction } = useBridge();
  const { tr, direction, locale } = useI18nSafe();
  const { resolvedTheme } = useTheme();
  const { reducedMotion } = useMotion();
  const [fullscreen, setFullscreen] = useState(false);
  const attachRequestedRef = useRef(false);

  const vm = snapshot.vm;
  const desktopWsBridgeUrl = getDesktopWsBridgeUrl(vm);

  useEffect(() => {
    if (vm.phase !== 'Ready' || !vm.desktopInstalled) {
      attachRequestedRef.current = false;
      return;
    }
    if (desktopWsBridgeUrl || attachRequestedRef.current) {
      return;
    }
    attachRequestedRef.current = true;
    void runAction((b) => invokeAttachDesktopViewport(b) ?? Promise.resolve(snapshot)).catch(
      () => undefined,
    );
  }, [vm.phase, vm.desktopInstalled, desktopWsBridgeUrl, runAction, snapshot]);

  useEffect(() => {
    if (!isTauriRuntime()) return undefined;
    let cancelled = false;
    void import('@tauri-apps/api/window')
      .then(async ({ getCurrentWindow }) => {
        const isFs = await getCurrentWindow().isFullscreen();
        if (!cancelled) {
          setFullscreen(Boolean(isFs));
        }
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, []);

  const applyFullscreen = useCallback((nextFullscreen: boolean) => {
    setFullscreen(nextFullscreen);
    if (!isTauriRuntime()) return;
    void import('@tauri-apps/api/window')
      .then(async ({ getCurrentWindow }) => {
        await getCurrentWindow().setFullscreen(nextFullscreen);
      })
      .catch(() => undefined);
  }, []);

  useEffect(() => {
    if (!fullscreen || vm.desktopTakeoverActive) return undefined;
    const onKeyDown = (evt: globalThis.KeyboardEvent) => {
      if (evt.key === 'Escape') {
        evt.preventDefault();
        applyFullscreen(false);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => {
      window.removeEventListener('keydown', onKeyDown);
    };
  }, [fullscreen, vm.desktopTakeoverActive, applyFullscreen]);

  const vmPhaseLabel = formatVmPhaseLabel(vm.phase, tr);

  return (
    <div
      className="sen-window-vm-detached"
      data-window-mode="vm_detached"
      data-testid="window-vm-detached"
      data-resolved-theme={resolvedTheme}
      data-reduced-motion={reducedMotion ? 'true' : 'false'}
      dir={direction}
      lang={locale}
    >
      <header className="sen-detached-header">
        <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
          <ComputerVmIcon size={18} />
          <strong>{tr.t('computer.desktop.detachedTitle')}</strong>
          <Badge tone={vm.phase === 'Ready' ? 'healthy' : 'warning'} mono>
            {vmPhaseLabel}
          </Badge>
          <Badge tone={vm.desktopTakeoverActive ? 'primary' : 'neutral'} mono>
            {vm.desktopTakeoverActive
              ? tr.t('computer.desktop.activeControl')
              : tr.t('computer.desktop.viewOnly')}
          </Badge>
        </div>
        <div style={{ display: 'inline-flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
          <span style={{ fontSize: 12, color: '#a3a3a3' }}>
            {tr.t('computer.desktop.releaseHint')}
          </span>
          <Button
            size="sm"
            variant={vm.desktopTakeoverActive ? 'secondary' : 'primary'}
            onClick={() => {
              void runAction((b) => b.setDesktopTakeover(!vm.desktopTakeoverActive));
            }}
          >
            {vm.desktopTakeoverActive
              ? tr.t('computer.desktop.releaseChord')
              : tr.t('computer.desktop.engageTakeover')}
          </Button>
          <Button
            size="sm"
            onClick={() => {
              applyFullscreen(!fullscreen);
            }}
          >
            {tr.t('computer.desktop.toggleFullscreen')}{' '}
            {fullscreen ? tr.t('computer.desktop.statusOn') : ''}
          </Button>
          <Button
            size="sm"
            variant="destructive"
            onClick={() => {
              void runAction((b) => b.closeDetachedDesktop());
            }}
          >
            {tr.t('computer.desktop.closeDetached')}
          </Button>
        </div>
      </header>

      <div className={['sen-detached-canvas-wrap', vm.desktopTakeoverActive ? 'is-takeover' : ''].filter(Boolean).join(' ')}>
        <Suspense fallback={null}>
          <VmVncViewport
            testId="vm-detached-canvas"
            className="sen-vnc-canvas"
            ariaLabel={tr.t('computer.desktop.detachedTitle')}
            wsUrl={desktopWsBridgeUrl}
            vmPhase={vm.phase}
            takeoverActive={vm.desktopTakeoverActive}
            onEngageTakeover={() => {
              if (!vm.desktopTakeoverActive) {
                void runAction((b) => b.setDesktopTakeover(true));
              }
            }}
            onReleaseTakeover={() => {
              if (vm.desktopTakeoverActive) {
                void runAction((b) => b.setDesktopTakeover(false));
              }
            }}
          />
        </Suspense>
        {(vm.phase === 'Stopped' || vm.phase === 'NotProvisioned') && (
          <Card variant="dashed">
            <div style={{ display: 'flex', alignItems: 'center', gap: 12, flexWrap: 'wrap' }}>
              <span>{tr.t('computer.desktop.unavailableTitle')}</span>
              <Button
                size="sm"
                variant="primary"
                onClick={() => {
                  void runAction((b) => b.startVm());
                }}
              >
                {tr.t('computer.desktop.startRestartVm')}
              </Button>
            </div>
          </Card>
        )}
      </div>
    </div>
  );
}

function DictationHudWindowView({ initialPhaseOverride }: { readonly initialPhaseOverride?: HudPhase }) {
  const { bridge, snapshot } = useBridge();
  const { direction, locale } = useI18nSafe();
  const { resolvedTheme } = useTheme();
  const { reducedMotion } = useMotion();

  const dict = snapshot.dictation;
  const [liveHud, setLiveHud] = useState<{
    readonly phase: HudPhase;
    readonly rmsLevel: number;
    readonly peakLevel: number;
    readonly committedText: string;
    readonly volatileText: string;
    readonly rtl: boolean;
    readonly noticeKind: AppSnapshot['dictation']['hudPreviewNoticeKind'];
    readonly transientNotice?: string | null;
    readonly animStyle: HudProcessingStyle;
  } | null>(null);
  const [liveMicSample, setLiveMicSample] = useState<{
    readonly rmsLevel: number;
    readonly peakLevel: number;
  } | null>(null);

  useEffect(() => {
    const unsubHud = bridge.subscribe('dictation://hud-state', (payload) => {
      setLiveHud(payload);
      if (payload.phase !== 'listening') {
        setLiveMicSample(null);
      }
    });
    const bridgeExt = bridge as unknown as BridgeWithVisibility;
    const unsubMic =
      typeof bridgeExt.onMicLevel === 'function'
        ? bridgeExt.onMicLevel((sample) => {
            const rmsLevel = Number.isFinite(sample.level) ? Math.max(0, Math.min(1, sample.level)) : 0;
            const peakLevel = Number.isFinite(sample.peak)
              ? Math.max(0, Math.min(1, sample.peak))
              : rmsLevel;
            setLiveMicSample({ rmsLevel, peakLevel });
          })
        : undefined;
    return () => {
      unsubHud();
      unsubMic?.();
    };
  }, [bridge]);

  const phase: HudPhase = initialPhaseOverride ?? liveHud?.phase ?? dict.hudPreviewPhase;
  const position: HudPosition = dict.hudPosition;

  return (
    <div
      className="sen-window-hud"
      data-window-mode="dictation_hud"
      data-testid="window-dictation-hud"
      data-resolved-theme={resolvedTheme}
      data-reduced-motion={reducedMotion ? 'true' : 'false'}
      dir={direction}
      lang={locale}
    >
      <Suspense fallback={null}>
        <FloatingDictationHud
          phase={phase}
        processingStyle={liveHud?.animStyle ?? dict.processingStyle}
        position={position}
        snapPosition={dict.hudSnapPosition}
        rmsLevel={liveMicSample?.rmsLevel ?? liveHud?.rmsLevel ?? dict.hudPreviewRms}
        peakLevel={liveMicSample?.peakLevel ?? liveHud?.peakLevel ?? Math.min(1, dict.hudPreviewRms + 0.16)}
        committedText={liveHud?.committedText ?? dict.hudPreviewCommitted}
        volatileText={liveHud?.volatileText ?? dict.hudPreviewVolatile}
        locale={locale}
        rtl={liveHud?.rtl ?? direction === 'rtl'}
        engineLabel={dict.speechEngine}
        handsFreeLocked={dict.shortcutMode === 'Tap'}
        noticeKind={null}
        noticeDetail={liveHud?.transientNotice ?? undefined}
        errorMessage={liveHud?.transientNotice ?? undefined}
      />
      </Suspense>
    </div>
  );
}

function ConfirmOverlayWindowView() {
  const { bridge, snapshot, runAction } = useBridge();
  const { direction, locale } = useI18nSafe();
  const { resolvedTheme } = useTheme();
  const { reducedMotion } = useMotion();
  const [activePrompt, setActivePrompt] = useState<RuntimeConfirmRequest | null>(null);
  const activePromptRef = useRef<RuntimeConfirmRequest | null>(null);
  const fallbackConfirmRef = useRef<RuntimeConfirmRequest>(snapshot.activeConfirmation);
  fallbackConfirmRef.current = snapshot.activeConfirmation;
  const exitTimerRef = useRef<number | null>(null);
  const promptGenRef = useRef<number>(0);
  const [overlayVisible, setOverlayVisible] = useState<boolean>(false);
  const overlayVisibleRef = useRef<boolean>(false);
  const [eventSnap, setEventSnap] = useState<string | null>(null);

  useEffect(() => {
    activePromptRef.current = activePrompt;
  }, [activePrompt]);

  useEffect(() => {
    overlayVisibleRef.current = overlayVisible;
  }, [overlayVisible]);

  useEffect(() => {
    let mounted = true;
    let enterRaf1: number | null = null;
    let enterRaf2: number | null = null;
    const bridgeExt = bridge as unknown as {
      readonly getActiveConfirmationPrompt?: () => Promise<RuntimeConfirmRequest | null>;
    };
    const cancelEnterRaf = () => {
      if (enterRaf1 !== null) {
        window.cancelAnimationFrame(enterRaf1);
        enterRaf1 = null;
      }
      if (enterRaf2 !== null) {
        window.cancelAnimationFrame(enterRaf2);
        enterRaf2 = null;
      }
    };
    const scheduleEnterVisible = (expectedGen: number) => {
      cancelEnterRaf();
      setOverlayVisible(false);
      enterRaf1 = window.requestAnimationFrame(() => {
        enterRaf1 = null;
        if (!mounted || promptGenRef.current !== expectedGen) return;
        enterRaf2 = window.requestAnimationFrame(() => {
          enterRaf2 = null;
          if (!mounted || promptGenRef.current !== expectedGen) return;
          setOverlayVisible(true);
        });
      });
    };
    const clearExitTimer = () => {
      if (exitTimerRef.current !== null) {
        window.clearTimeout(exitTimerRef.current);
        exitTimerRef.current = null;
      }
    };
    const scheduleClearPrompt = (expectedGen: number, resolvedTok: string | null) => {
      clearExitTimer();
      exitTimerRef.current = window.setTimeout(() => {
        exitTimerRef.current = null;
        if (!mounted || promptGenRef.current !== expectedGen) return;
        setActivePrompt((prev) => {
          const prevTok = prev ? prev.botTokenHex || prev.id : null;
          if (resolvedTok && prevTok && prevTok !== resolvedTok) {
            return prev;
          }
          return null;
        });
      }, 180);
    };
    const syncActivePrompt = () => {
      if (typeof bridgeExt.getActiveConfirmationPrompt !== 'function') return;
      void bridgeExt
        .getActiveConfirmationPrompt()
        .then((req) => {
          if (!mounted) return;
          const resolvedReq =
            req ?? (!isTauriRuntime() ? fallbackConfirmRef.current : null);
          if (resolvedReq) {
            const nextGen = (promptGenRef.current += 1);
            clearExitTimer();
            setActivePrompt(resolvedReq);
            scheduleEnterVisible(nextGen);
          } else {
            cancelEnterRaf();
            setOverlayVisible(false);
            setActivePrompt(null);
          }
        })
        .catch(() => undefined);
    };
    syncActivePrompt();
    const coldStartRetryTimer = window.setTimeout(() => {
      if (mounted && activePromptRef.current === null) {
        syncActivePrompt();
      }
    }, 220);

    const unsubOpen = bridge.subscribe('confirm://prompt-opened', (req) => {
      if (!mounted) return;
      const nextGen = (promptGenRef.current += 1);
      clearExitTimer();
      setActivePrompt(req);
      scheduleEnterVisible(nextGen);
    });
    const unsubResolved = bridge.subscribe('confirm://prompt-resolved', (evt) => {
      if (!mounted) return;
      const cur = activePromptRef.current;
      const resolvedTok =
        typeof evt.id === 'string' && evt.id.trim().length > 0 ? evt.id.trim() : null;
      const curTok = cur ? cur.botTokenHex || cur.id : null;
      if (resolvedTok && curTok && resolvedTok !== curTok) {
        return;
      }
      cancelEnterRaf();
      setOverlayVisible(false);
      scheduleClearPrompt(promptGenRef.current, resolvedTok);
    });

    let unlistenVis: (() => void) | null = null;
    if (isTauriRuntime()) {
      void import('@tauri-apps/api/event')
        .then(({ listen }) =>
          listen<{ readonly visible?: boolean; readonly position?: string }>(
            'dictator-liberated://confirm-visibility',
            (evt) => {
              if (!mounted) return;
              if (typeof evt.payload.position === 'string' && evt.payload.position.trim()) {
                setEventSnap(evt.payload.position.trim().toLowerCase().replace(/_/g, '-'));
              }
              if (typeof evt.payload.visible === 'boolean') {
                if (evt.payload.visible) {
                  clearExitTimer();
                  if (activePromptRef.current === null) {
                    syncActivePrompt();
                  } else if (!overlayVisibleRef.current) {
                    const nextGen = (promptGenRef.current += 1);
                    scheduleEnterVisible(nextGen);
                  }
                } else {
                  cancelEnterRaf();
                  setOverlayVisible(false);
                  scheduleClearPrompt(promptGenRef.current, null);
                }
              }
            },
          ),
        )
        .then((fn) => {
          if (mounted) {
            unlistenVis = fn;
          } else {
            fn();
          }
        })
        .catch(() => undefined);
    }

    return () => {
      mounted = false;
      window.clearTimeout(coldStartRetryTimer);
      cancelEnterRaf();
      clearExitTimer();
      unsubOpen();
      unsubResolved();
      unlistenVis?.();
    };
  }, [bridge]);

  const resolvedSnap = (
    eventSnap ??
    snapshot.dictation.hudSnapPosition ??
    'bottom-center'
  )
    .toLowerCase()
    .replace(/_/g, '-');
  const confirmAnchor = resolvedSnap.startsWith('top-')
    ? 'top'
    : resolvedSnap.startsWith('bottom-')
      ? 'bottom'
      : resolvedSnap === 'center-left'
        ? 'left'
        : resolvedSnap === 'center-right'
          ? 'right'
          : 'center';

  return (
    <div
      className="sen-window-confirm-overlay"
      data-window-mode="confirm_overlay"
      data-testid="window-confirm-overlay"
      data-resolved-theme={resolvedTheme}
      data-reduced-motion={reducedMotion ? 'true' : 'false'}
      data-overlay-visible={overlayVisible && activePrompt !== null ? 'true' : 'false'}
      data-confirm-anchor={confirmAnchor}
      data-confirm-snap={resolvedSnap}
      dir={direction}
      lang={locale}
    >
      <ConfirmDialog
        open={activePrompt !== null}
        floatingOverlay
        title={activePrompt?.title ?? ''}
        toolLabel={activePrompt?.toolLabel ?? ''}
        callerOrigin={activePrompt?.callerOrigin}
        detailBody={activePrompt?.detailBody ?? ''}
        telegramPreview={activePrompt?.telegramPreview ?? null}
        allowRemember={activePrompt?.allowRememberCheckbox ?? true}
        data-testid="floating-confirm-dialog"
        onApprove={(remember) => {
          if (!activePrompt) return;
          const tok = activePrompt.botTokenHex || activePrompt.id;
          setOverlayVisible(false);
          void runAction((b) => b.resolveConfirmation('desktop', 'approved', remember, tok)).catch(
            () => undefined,
          );
        }}
        onDecline={() => {
          if (!activePrompt) return;
          const tok = activePrompt.botTokenHex || activePrompt.id;
          setOverlayVisible(false);
          void runAction((b) => b.resolveConfirmation('desktop', 'declined', false, tok)).catch(
            () => undefined,
          );
        }}
      />
    </div>
  );
}

function ReplyToastWindowView() {
  const { bridge } = useBridge();
  const { direction, locale } = useI18nSafe();
  const { resolvedTheme } = useTheme();
  const { reducedMotion } = useMotion();
  const [payload, setPayload] = useState<ReplyToastPayload | null>(null);
  const payloadRef = useRef<ReplyToastPayload | null>(null);
  const exitTimerRef = useRef<number | null>(null);
  const toastGenRef = useRef<number>(0);
  const [visible, setVisible] = useState<boolean>(false);
  const visibleRef = useRef<boolean>(false);

  useEffect(() => {
    payloadRef.current = payload;
  }, [payload]);

  useEffect(() => {
    visibleRef.current = visible;
  }, [visible]);

  useEffect(() => {
    let mounted = true;
    let enterRaf1: number | null = null;
    let enterRaf2: number | null = null;
    const cancelEnterRaf = () => {
      if (enterRaf1 !== null) {
        window.cancelAnimationFrame(enterRaf1);
        enterRaf1 = null;
      }
      if (enterRaf2 !== null) {
        window.cancelAnimationFrame(enterRaf2);
        enterRaf2 = null;
      }
    };
    const scheduleEnterVisible = (expectedGen: number) => {
      cancelEnterRaf();
      setVisible(false);
      enterRaf1 = window.requestAnimationFrame(() => {
        enterRaf1 = null;
        if (!mounted || toastGenRef.current !== expectedGen) return;
        enterRaf2 = window.requestAnimationFrame(() => {
          enterRaf2 = null;
          if (!mounted || toastGenRef.current !== expectedGen) return;
          setVisible(true);
        });
      });
    };
    const clearExitTimer = () => {
      if (exitTimerRef.current !== null) {
        window.clearTimeout(exitTimerRef.current);
        exitTimerRef.current = null;
      }
    };
    const scheduleClearToast = (expectedGen: number) => {
      clearExitTimer();
      exitTimerRef.current = window.setTimeout(() => {
        exitTimerRef.current = null;
        if (mounted && toastGenRef.current === expectedGen) {
          setPayload(null);
        }
      }, 220);
    };
    const fetchActive = (): Promise<ReplyToastPayload | null> => {
      if (typeof bridge.getActiveReplyToast === 'function') {
        return bridge.getActiveReplyToast();
      }
      if (isTauriRuntime()) {
        return invoke<ReplyToastPayload | null>('get_active_reply_toast');
      }
      return Promise.resolve(null);
    };
    const syncActive = () => {
      void fetchActive()
        .then((res) => {
          if (!mounted) return;
          if (res && res.conversationId) {
            const nextGen = (toastGenRef.current += 1);
            clearExitTimer();
            setPayload(res);
            scheduleEnterVisible(nextGen);
          } else {
            cancelEnterRaf();
            setVisible(false);
            setPayload(null);
          }
        })
        .catch(() => undefined);
    };
    syncActive();
    const coldTimer = window.setTimeout(() => {
      if (mounted && payloadRef.current === null) {
        syncActive();
      }
    }, 220);

    let unlisten: (() => void) | null = null;
    if (isTauriRuntime()) {
      void import('@tauri-apps/api/event')
        .then(({ listen }) =>
          listen<{ readonly visible?: boolean; readonly payload?: ReplyToastPayload }>(
            'dictator-liberated://reply-toast',
            (evt) => {
              if (!mounted) return;
              const eventPayload = evt.payload;
              let isNewPayload = false;
              if (eventPayload.payload && eventPayload.payload.conversationId) {
                const prev = payloadRef.current;
                isNewPayload =
                  !prev ||
                  prev.conversationId !== eventPayload.payload.conversationId ||
                  prev.timestampMs !== eventPayload.payload.timestampMs;
                clearExitTimer();
                setPayload(eventPayload.payload);
              }
              if (typeof eventPayload.visible === 'boolean') {
                if (eventPayload.visible) {
                  clearExitTimer();
                  if (isNewPayload || !visibleRef.current) {
                    const nextGen = (toastGenRef.current += 1);
                    scheduleEnterVisible(nextGen);
                  }
                } else {
                  cancelEnterRaf();
                  setVisible(false);
                  scheduleClearToast(toastGenRef.current);
                }
              } else if (isNewPayload) {
                const nextGen = (toastGenRef.current += 1);
                scheduleEnterVisible(nextGen);
              }
            },
          ),
        )
        .then((fn) => {
          if (mounted) {
            unlisten = fn;
          } else {
            fn();
          }
        })
        .catch(() => undefined);
    }

    return () => {
      mounted = false;
      window.clearTimeout(coldTimer);
      cancelEnterRaf();
      clearExitTimer();
      unlisten?.();
    };
  }, [bridge]);

  const dismissNow = useCallback(() => {
    setVisible(false);
    if (typeof bridge.dismissReplyToast === 'function') {
      void bridge.dismissReplyToast().catch(() => undefined);
    } else if (isTauriRuntime()) {
      void invoke('dismiss_reply_toast').catch(() => undefined);
    }
  }, [bridge]);

  const handleOpenChat = useCallback(() => {
    const cur = payloadRef.current;
    if (!cur?.conversationId) return;
    setVisible(false);
    if (typeof bridge.openChatFromReplyToast === 'function') {
      void bridge.openChatFromReplyToast(cur.conversationId).catch(() => undefined);
    } else if (isTauriRuntime()) {
      void invoke('open_chat_from_reply_toast', { conversationId: cur.conversationId }).catch(
        () => undefined,
      );
    }
  }, [bridge]);

  const handleDismiss = useCallback(
    (e: React.MouseEvent) => {
      e.stopPropagation();
      dismissNow();
    },
    [dismissNow],
  );

  const isRu = locale === 'ru';

  return (
    <div
      className="sen-window-reply-toast"
      data-window-mode="reply_toast"
      data-testid="window-reply-toast"
      data-resolved-theme={resolvedTheme}
      data-reduced-motion={reducedMotion ? 'true' : 'false'}
      data-overlay-visible={visible && payload !== null ? 'true' : 'false'}
      dir={direction}
      lang={locale}
    >
      {payload ? (
        <div
          className="sen-reply-toast-card"
          role="button"
          tabIndex={0}
          data-testid="reply-toast-card"
          onClick={handleOpenChat}
          onKeyDown={(e) => {
            if (e.key === 'Enter' || e.key === ' ') {
              e.preventDefault();
              handleOpenChat();
            } else if (e.key === 'Escape') {
              e.preventDefault();
              dismissNow();
            }
          }}
        >
          <span className="sen-reply-toast-orb" aria-hidden="true">
            <Suspense fallback={null}>
              <AiParticleOrb mode="active" size={44} />
            </Suspense>
          </span>
          <div className="sen-reply-toast-content">
            <div className="sen-reply-toast-head">
              <span className="sen-reply-toast-title">{payload.title || 'Dictator'}</span>
              {payload.model ? (
                <span className="sen-reply-toast-model">{payload.model}</span>
              ) : null}
            </div>
            <p className="sen-reply-toast-preview">{payload.preview}</p>
            <span className="sen-reply-toast-hint">
              {isRu ? 'Нажмите, чтобы перейти в чат' : 'Click to open chat'}
            </span>
          </div>
          <button
            type="button"
            className="sen-reply-toast-close"
            aria-label={isRu ? 'Закрыть уведомление' : 'Dismiss notification'}
            onClick={handleDismiss}
          >
            <CloseXIcon size={13} />
          </button>
        </div>
      ) : null}
    </div>
  );
}

function useOverlayWindowVisibility(eventName: string): boolean {
  const [overlayVisible, setOverlayVisible] = useState<boolean>(false);
  const visibleRef = useRef<boolean>(false);

  useEffect(() => {
    visibleRef.current = overlayVisible;
  }, [overlayVisible]);

  useEffect(() => {
    let mounted = true;
    let enterRaf1: number | null = null;
    let enterRaf2: number | null = null;
    const cancelEnterRaf = () => {
      if (enterRaf1 !== null) {
        window.cancelAnimationFrame(enterRaf1);
        enterRaf1 = null;
      }
      if (enterRaf2 !== null) {
        window.cancelAnimationFrame(enterRaf2);
        enterRaf2 = null;
      }
    };
    const scheduleEnterVisible = () => {
      cancelEnterRaf();
      setOverlayVisible(false);
      enterRaf1 = window.requestAnimationFrame(() => {
        enterRaf1 = null;
        if (!mounted) return;
        enterRaf2 = window.requestAnimationFrame(() => {
          enterRaf2 = null;
          if (!mounted) return;
          setOverlayVisible(true);
        });
      });
    };

    scheduleEnterVisible();

    let unlisten: (() => void) | null = null;
    if (isTauriRuntime()) {
      void import('@tauri-apps/api/event')
        .then(({ listen }) =>
          listen<{ readonly visible?: boolean }>(eventName, (evt) => {
            if (!mounted || typeof evt.payload?.visible !== 'boolean') return;
            if (evt.payload.visible) {
              if (!visibleRef.current) {
                scheduleEnterVisible();
              }
            } else {
              cancelEnterRaf();
              setOverlayVisible(false);
            }
          }),
        )
        .then((fn) => {
          if (mounted) {
            unlisten = fn;
          } else {
            fn();
          }
        })
        .catch(() => undefined);
    }

    return () => {
      mounted = false;
      cancelEnterRaf();
      unlisten?.();
    };
  }, [eventName]);

  return overlayVisible;
}

function TrayPopoverWindowView({
  resolvedTheme,
  reducedMotion,
  isPageHidden,
  direction,
  locale,
  onQuitRequested,
}: {
  readonly resolvedTheme: string;
  readonly reducedMotion: boolean;
  readonly isPageHidden: boolean;
  readonly direction: 'ltr' | 'rtl';
  readonly locale: SupportedLocale;
  readonly onQuitRequested: () => void;
}) {
  const overlayVisible = useOverlayWindowVisibility('dictator-liberated://tray-visibility');
  return (
    <div
      className="sen-window-popover"
      data-window-mode="tray_popover"
      data-testid="window-tray-popover"
      data-resolved-theme={resolvedTheme}
      data-reduced-motion={reducedMotion ? 'true' : 'false'}
      data-timers-paused={isPageHidden ? 'true' : 'false'}
      data-overlay-visible={overlayVisible ? 'true' : 'false'}
      dir={direction}
      lang={locale}
    >
      <Suspense fallback={null}>
        <TrayPopoverScreen standalone onQuitRequested={onQuitRequested} />
      </Suspense>
    </div>
  );
}

function PermissionGuideWindowView({
  resolvedTheme,
  reducedMotion,
  direction,
  locale,
  target,
  granted,
  onOpenOsSettings,
}: {
  readonly resolvedTheme: string;
  readonly reducedMotion: boolean;
  readonly direction: 'ltr' | 'rtl';
  readonly locale: SupportedLocale;
  readonly target: PermissionTarget;
  readonly granted: boolean;
  readonly onOpenOsSettings: (permTarget: PermissionTarget) => void;
}) {
  const overlayVisible = useOverlayWindowVisibility(
    'dictator-liberated://permission-guide-visibility',
  );
  return (
    <div
      className="sen-window-permission-guide"
      data-window-mode="permission_guide"
      data-testid="window-permission-guide"
      data-resolved-theme={resolvedTheme}
      data-reduced-motion={reducedMotion ? 'true' : 'false'}
      data-overlay-visible={overlayVisible ? 'true' : 'false'}
      dir={direction}
      lang={locale}
    >
      <Suspense fallback={null}>
        <PermissionGuideOverlay
          visible
          targetPermission={target}
          granted={granted}
          onOpenOsSettings={onOpenOsSettings}
        />
      </Suspense>
    </div>
  );
}

interface SelectRevealOrigin {
  readonly x: number;
  readonly y: number;
}

interface SidebarSelectOption<T extends string = string> extends SelectMenuOption<T> {
  readonly icon?: ReactNode;
}

function LocaleFlagIcon({
  locale,
  'data-testid': dataTestId,
}: {
  readonly locale: SupportedLocale;
  readonly 'data-testid'?: string;
}) {
  const clipId = useId();

  return (
    <svg
      width={18}
      height={13}
      viewBox="0 0 18 13"
      fill="none"
      aria-hidden="true"
      className="sen-locale-flag-svg"
      data-flag-locale={locale}
      data-testid={dataTestId}
    >
      <defs>
        <clipPath id={clipId}>
          <rect width="18" height="13" rx="2" />
        </clipPath>
      </defs>
      <g clipPath={`url(#${clipId})`}>
        {locale === 'en' ? (
          <>
            <rect width="18" height="13" fill="#012169" />
            <path d="M0 0 L18 13 M18 0 L0 13" stroke="#FFFFFF" strokeWidth="2.6" />
            <path d="M0 0 L18 13 M18 0 L0 13" stroke="#C8102E" strokeWidth="1.2" />
            <path d="M9 0 V13 M0 6.5 H18" stroke="#FFFFFF" strokeWidth="3.6" />
            <path d="M9 0 V13 M0 6.5 H18" stroke="#C8102E" strokeWidth="2" />
          </>
        ) : locale === 'ru' ? (
          <>
            <rect width="18" height="4.34" y="0" fill="#FFFFFF" />
            <rect width="18" height="4.34" y="4.33" fill="#0039A6" />
            <rect width="18" height="4.34" y="8.66" fill="#D52B1E" />
          </>
        ) : locale === 'uk' ? (
          <>
            <rect width="18" height="6.5" y="0" fill="#0057B7" />
            <rect width="18" height="6.5" y="6.5" fill="#FFD700" />
          </>
        ) : locale === 'es' ? (
          <>
            <rect width="18" height="3.25" y="0" fill="#AA151B" />
            <rect width="18" height="6.5" y="3.25" fill="#F1BF00" />
            <rect width="18" height="3.25" y="9.75" fill="#AA151B" />
            <rect x="3.5" y="4.8" width="2.1" height="3.4" rx="0.5" fill="#AA151B" />
            <circle cx="4.55" cy="6.4" r="0.65" fill="#F1BF00" />
          </>
        ) : locale === 'it' ? (
          <>
            <rect width="6" height="13" x="0" fill="#009246" />
            <rect width="6" height="13" x="6" fill="#FFFFFF" />
            <rect width="6" height="13" x="12" fill="#CE2B37" />
          </>
        ) : (
          <>
            <rect width="18" height="4.34" y="0" fill="#239F40" />
            <rect width="18" height="4.34" y="4.33" fill="#FFFFFF" />
            <rect width="18" height="4.34" y="8.66" fill="#DA0000" />
            <circle cx="9" cy="6.5" r="1.3" fill="#DA0000" />
          </>
        )}
      </g>
      <rect
        x="0.35"
        y="0.35"
        width="17.3"
        height="12.3"
        rx="1.8"
        fill="none"
        stroke="rgba(128, 128, 128, 0.35)"
        strokeWidth="0.7"
      />
    </svg>
  );
}

interface SidebarSelectRowProps<T extends string = string> {
  readonly icon: ReactNode;
  readonly label: string;
  readonly ariaLabel: string;
  readonly value: T;
  readonly valueAccessory?: ReactNode;
  readonly options: readonly SidebarSelectOption<T>[];
  readonly onChange: (value: T, origin?: SelectRevealOrigin) => void;
  readonly 'data-testid'?: string;
}

function SidebarSelectRow<T extends string = string>({
  icon,
  label,
  ariaLabel,
  value,
  valueAccessory,
  options,
  onChange,
  'data-testid': dataTestId,
}: SidebarSelectRowProps<T>) {
  const [open, setOpen] = useState(false);
  const [activeIndex, setActiveIndex] = useState(0);
  const rootRef = useRef<HTMLDivElement | null>(null);
  const triggerRef = useRef<HTMLButtonElement | null>(null);
  const listboxId = useId();

  const selectedOption = options.find((opt) => opt.value === value);

  const resolveOrigin = (evt?: { clientX: number; clientY: number }): SelectRevealOrigin => {
    if (evt && (evt.clientX !== 0 || evt.clientY !== 0)) {
      return { x: evt.clientX, y: evt.clientY };
    }
    const rect = (triggerRef.current ?? rootRef.current)?.getBoundingClientRect();
    if (rect && (rect.width > 0 || rect.height > 0)) {
      return { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 };
    }
    const vw = typeof window !== 'undefined' ? window.innerWidth : 1280;
    const vh = typeof window !== 'undefined' ? window.innerHeight : 800;
    return { x: Math.min(128, vw / 4), y: Math.max(48, vh - 140) };
  };

  const openMenu = () => {
    const idx = Math.max(
      0,
      options.findIndex((opt) => opt.value === value),
    );
    setActiveIndex(idx);
    setOpen(true);
  };

  const commitOption = (opt: SidebarSelectOption<T>, origin?: SelectRevealOrigin) => {
    if (opt.disabled) return;
    flushSync(() => {
      setOpen(false);
    });
    triggerRef.current?.focus();
    onChange(opt.value, origin);
  };

  const handleKeyDown = (evt: KeyboardEvent<HTMLElement>) => {
    if (!open) {
      if (evt.key === 'ArrowDown' || evt.key === 'ArrowUp' || evt.key === 'Enter' || evt.key === ' ') {
        evt.preventDefault();
        openMenu();
      }
      return;
    }

    if (evt.key === 'Escape') {
      evt.preventDefault();
      setOpen(false);
      triggerRef.current?.focus();
      return;
    }

    if (evt.key === 'ArrowDown') {
      evt.preventDefault();
      setActiveIndex((prev) => (options.length === 0 ? 0 : (prev + 1) % options.length));
      return;
    }

    if (evt.key === 'ArrowUp') {
      evt.preventDefault();
      setActiveIndex((prev) =>
        options.length === 0 ? 0 : (prev - 1 + options.length) % options.length,
      );
      return;
    }

    if (evt.key === 'Home') {
      evt.preventDefault();
      setActiveIndex(0);
      return;
    }

    if (evt.key === 'End') {
      evt.preventDefault();
      setActiveIndex(Math.max(0, options.length - 1));
      return;
    }

    if (evt.key === 'Enter') {
      evt.preventDefault();
      const target = options[activeIndex];
      if (target) {
        commitOption(target, resolveOrigin());
      }
    }
  };

  const activeOption = options[activeIndex];

  return (
    <div ref={rootRef} className="sen-sidebar-select-wrap" data-testid={dataTestId}>
      <button
        ref={triggerRef}
        type="button"
        role="combobox"
        title={label}
        aria-label={ariaLabel}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={listboxId}
        aria-activedescendant={open && activeOption ? `${listboxId}-${activeOption.value}` : undefined}
        className={['sen-nav-item', 'sen-sidebar-select-btn', open ? 'is-open' : '']
          .filter(Boolean)
          .join(' ')}
        onClick={() => {
          if (open) {
            setOpen(false);
          } else {
            openMenu();
          }
        }}
        onKeyDown={handleKeyDown}
      >
        <span className="sen-nav-item-main">
          <span className="sen-nav-item-left">
            <span className="sen-nav-item-icon">{icon}</span>
            <span className="sen-nav-item-label">{label}</span>
          </span>
          <span className="sen-sidebar-select-meta">
            {valueAccessory ? <span className="sen-sidebar-select-accessory">{valueAccessory}</span> : null}
            <span className="sen-sidebar-select-value">{selectedOption?.label ?? value}</span>
            <span className="sen-sidebar-select-chevron">
              <ChevronDownIcon size={13} />
            </span>
          </span>
        </span>
      </button>

      <AnchoredMenuPortal
        open={open}
        anchorRef={triggerRef}
        onClose={() => {
          setOpen(false);
        }}
        align="stretch"
        minWidth={224}
        className="sen-selectmenu-popover sen-selectmenu-popover--portal"
        onKeyDown={handleKeyDown}
      >
        <ul id={listboxId} role="listbox" aria-label={ariaLabel} className="sen-selectmenu-listbox">
          {options.map((opt, idx) => {
            const isSelected = opt.value === value;
            const isActive = idx === activeIndex;
            return (
              <li
                key={opt.value}
                id={`${listboxId}-${opt.value}`}
                role="option"
                aria-selected={isSelected}
                aria-disabled={opt.disabled}
                className={[
                  'sen-selectmenu-option',
                  isSelected ? 'is-selected' : '',
                  isActive ? 'is-active' : '',
                ]
                  .filter(Boolean)
                  .join(' ')}
                onMouseEnter={() => {
                  setActiveIndex(idx);
                }}
                onClick={(evt) => {
                  commitOption(opt, resolveOrigin({ clientX: evt.clientX, clientY: evt.clientY }));
                }}
              >
                <div className="sen-sidebar-select-option-lead">
                  {opt.icon ? <span className="sen-sidebar-select-option-icon">{opt.icon}</span> : null}
                  <div className="sen-selectmenu-option-text">
                    <span className="sen-selectmenu-option-label">{opt.label}</span>
                    {opt.detail ? (
                      <span className="sen-selectmenu-option-detail">{opt.detail}</span>
                    ) : null}
                  </div>
                </div>
                {isSelected ? <CheckIcon size={14} /> : null}
              </li>
            );
          })}
        </ul>
      </AnchoredMenuPortal>
    </div>
  );
}

/* ============================================================================
 * 5. Main App Shell Component (?window=main)
 * ============================================================================ */

function sanitizeNavigableScreen(id: ScreenId): ScreenId {
  return id;
}

interface SidebarStatusFooterProps {
  readonly isChatScreen: boolean;
  readonly isWorkspaceSetupInProgress: boolean;
  readonly vmPhase: VmPhase;
  readonly vmStatusLabel: string;
  readonly sidebarActivity: ReplyToastPayload | null;
  readonly onClearActivity: () => void;
  readonly onOpenChatActivity: (conversationId: string) => void;
  readonly onNavigateHome: () => void;
}

function SidebarStatusFooter({
  isChatScreen,
  isWorkspaceSetupInProgress,
  vmPhase,
  vmStatusLabel,
  sidebarActivity,
  onClearActivity,
  onOpenChatActivity,
  onNavigateHome,
}: SidebarStatusFooterProps) {
  const { bridge, snapshot } = useBridge();
  const locale = snapshot.locale;
  const [sidebarHudPhase, setSidebarHudPhase] = useState<string>('hidden-armed');
  const [sidebarMicLevel, setSidebarMicLevel] = useState<number>(0);

  useEffect(() => {
    const unsubHud = bridge.subscribe('dictation://hud-state', (evt) => {
      setSidebarHudPhase(evt.phase);
      if (evt.phase !== 'listening' && evt.phase !== 'transcribing') {
        setSidebarMicLevel(0);
      }
    });

    const bridgeExt = bridge as unknown as BridgeWithVisibility;
    const unsubMic =
      typeof bridgeExt.onMicLevel === 'function'
        ? bridgeExt.onMicLevel((sample) => {
            const lvl = Number.isFinite(sample.level) ? Math.max(0, Math.min(1, sample.level)) : 0;
            setSidebarMicLevel(lvl);
          })
        : undefined;

    return () => {
      unsubHud();
      unsubMic?.();
    };
  }, [bridge]);

  const activeReply = !isChatScreen ? sidebarActivity : null;
  const hasActivity = activeReply !== null;
  const isMicActive =
    sidebarHudPhase === 'listening' ||
    sidebarHudPhase === 'transcribing' ||
    sidebarHudPhase === 'processing' ||
    sidebarMicLevel > 0.03;
  const sidebarOrbMode: ParticleOrbMode =
    vmPhase === 'Failed'
      ? 'error'
      : isMicActive || hasActivity || isWorkspaceSetupInProgress
        ? 'active'
        : vmPhase === 'Ready'
          ? 'ready'
          : 'idle';
  const sidebarRightStatus =
    sidebarHudPhase === 'listening'
      ? locale === 'ru'
        ? 'Слушаю…'
        : 'Listening…'
      : sidebarHudPhase === 'transcribing' || sidebarHudPhase === 'processing'
        ? locale === 'ru'
          ? 'Обработка…'
          : 'Processing…'
        : vmStatusLabel;

  return (
    <div
      className={[
        'sen-sidebar-footer',
        hasActivity ? 'is-has-activity' : '',
        isMicActive ? 'is-mic-active' : '',
      ]
        .filter(Boolean)
        .join(' ')}
      data-testid="sidebar-status-footer"
      data-has-activity={hasActivity ? 'true' : 'false'}
      data-orb-mode={sidebarOrbMode}
    >
      {activeReply ? (
        <div
          key={activeReply.timestampMs}
          className="sen-sidebar-reply-bubble"
          role="status"
          aria-live="polite"
          data-testid="sidebar-reply-bubble"
        >
          <button
            type="button"
            className="sen-sidebar-reply-bubble-btn"
            data-testid="sidebar-reply-bubble-btn"
            title={`${activeReply.title || 'Dictator'} — ${activeReply.preview}`}
            onClick={() => onOpenChatActivity(activeReply.conversationId)}
          >
            <span className="sen-sidebar-activity-head">
              <span className="sen-sidebar-reply-bubble-title">
                {activeReply.title || 'Dictator'}
              </span>
            </span>
            <span
              className="sen-sidebar-activity-preview"
              data-testid="sidebar-activity-preview"
            >
              {activeReply.preview}
            </span>
            <span className="sen-sidebar-activity-hint">
              {locale === 'ru' ? 'Открыть чат' : 'Open chat'}
            </span>
          </button>
          <button
            type="button"
            className="sen-sidebar-activity-dismiss"
            data-testid="sidebar-activity-dismiss"
            aria-label={locale === 'ru' ? 'Скрыть уведомление' : 'Dismiss notification'}
            onClick={onClearActivity}
          >
            <CloseXIcon size={12} />
          </button>
        </div>
      ) : null}

      <div className="sen-sidebar-footer-row">
        <button
          type="button"
          className="sen-sidebar-status-btn"
          data-testid="sidebar-status-action-btn"
          title={
            activeReply
              ? `${activeReply.title || 'Dictator'} — ${activeReply.preview}`
              : `Dictator · ${sidebarRightStatus}`
          }
          onClick={() => {
            if (activeReply) {
              onOpenChatActivity(activeReply.conversationId);
            } else {
              onNavigateHome();
            }
          }}
        >
          <span className="sen-sidebar-orb-wrap" aria-hidden="true">
            <Suspense fallback={null}>
              <AiParticleOrb
                mode={sidebarOrbMode}
                size={isChatScreen ? 32 : 38}
                audioLevel={sidebarMicLevel}
              />
            </Suspense>
          </span>

          <span className="sen-sidebar-status-lead">
            <span className="sen-sidebar-status-title">Dictator</span>
          </span>
          <span className="sen-sidebar-meta-muted">{sidebarRightStatus}</span>
        </button>
      </div>
    </div>
  );
}

function isTauriLinuxWebKit(): boolean {
  if (typeof navigator === 'undefined') return false;
  return (
    isTauriRuntime() &&
    /Linux/i.test(navigator.userAgent) &&
    !/Chrome|Chromium/i.test(navigator.userAgent)
  );
}

export interface AppShellProps {
  readonly windowModeOverride?: DesktopWindowMode;
  readonly initialScreenOverride?: ScreenId;
  readonly initialStateOverride?: AnyScreenStateId;
  readonly permissionTargetOverride?: PermissionTarget;
}

export function AppShell({
  windowModeOverride,
  initialScreenOverride,
  initialStateOverride,
  permissionTargetOverride,
}: AppShellProps) {
  const { bridge, snapshot, activeToast, dismissToast, pushToast, runAction } = useBridge();
  const { mode: themeMode, resolvedTheme, setMode: setThemeModeLocal } = useTheme();
  const { reducedMotion, setPreference: setMotionPrefLocal } = useMotion();
  const { locale, direction, tr, setLocale: setLocaleLocal } = useI18nSafe();

  useEffect(() => {
    if (typeof window === 'undefined' || typeof document === 'undefined') {
      return undefined;
    }

    const isEditableTarget = (target: EventTarget | null): boolean => {
      if (!(target instanceof Element)) return false;
      if (target instanceof HTMLElement && target.isContentEditable) return true;
      return Boolean(
        target.closest('input, textarea, select, [contenteditable]:not([contenteditable="false"])'),
      );
    };

    const isSelectableTarget = (target: EventTarget | null): boolean => {
      if (!(target instanceof Element)) return false;
      if (isEditableTarget(target)) return true;
      return Boolean(
        target.closest(
          'code, pre, .sen-log-box, .sen-mono-block, .sen-code-snippet, .sen-selectable-text, [data-selectable="true"]',
        ),
      );
    };

    const pressedSideButtons = new Set<number>();
    const pendingAuxClickSuppress = new Set<number>();
    const auxSuppressTimers = new Map<number, number>();

    const clearAuxSuppressTimer = (button: number) => {
      const existing = auxSuppressTimers.get(button);
      if (existing !== undefined) {
        window.clearTimeout(existing);
        auxSuppressTimers.delete(button);
      }
    };

    const scheduleAuxSuppressCleanup = (button: number) => {
      clearAuxSuppressTimer(button);
      const timer = window.setTimeout(() => {
        pendingAuxClickSuppress.delete(button);
        auxSuppressTimers.delete(button);
      }, 120);
      auxSuppressTimers.set(button, timer);
    };

    const triggerSideNav = (button: number) => {
      if (!canUseSideHistoryNavRef.current) return;
      const dir = button === 3 ? 'back' : button === 4 ? 'forward' : null;
      if (!dir) return;
      const now = Date.now();
      const nativeDelta = now - lastNativeSideNavAtRef.current[dir];
      if (nativeDelta >= 0 && nativeDelta < 120) {
        return;
      }
      lastDomSideNavAtRef.current[dir] = now;
      if (dir === 'back') {
        handleGoBackRef.current();
      } else {
        handleGoForwardRef.current();
      }
    };

    const handleMouseSideButton = (evt: globalThis.MouseEvent) => {
      if (evt.button !== 3 && evt.button !== 4) return;
      evt.preventDefault();
      evt.stopPropagation();

      if (evt.type === 'mousedown') {
        pressedSideButtons.add(evt.button);
        pendingAuxClickSuppress.delete(evt.button);
        clearAuxSuppressTimer(evt.button);
        triggerSideNav(evt.button);
        return;
      }

      if (evt.type === 'mouseup') {
        const wasDown = pressedSideButtons.delete(evt.button);
        pendingAuxClickSuppress.add(evt.button);
        scheduleAuxSuppressCleanup(evt.button);
        if (!wasDown) {
          triggerSideNav(evt.button);
        }
        return;
      }

      // auxclick
      const isPressed = pressedSideButtons.has(evt.button);
      const wasSuppressed = pendingAuxClickSuppress.delete(evt.button);
      clearAuxSuppressTimer(evt.button);
      if (!isPressed && !wasSuppressed) {
        triggerSideNav(evt.button);
      }
    };

    const handleWindowBlur = () => {
      pressedSideButtons.clear();
      pendingAuxClickSuppress.clear();
      for (const timer of auxSuppressTimers.values()) {
        window.clearTimeout(timer);
      }
      auxSuppressTimers.clear();
    };

    const handleKeyDown = (evt: globalThis.KeyboardEvent) => {
      if (evt.key === 'Tab') {
        const recording = Boolean(
          document.querySelector('[data-testid="shortcut-recorder"] [aria-pressed="true"]'),
        );
        if (!recording && !isEditableTarget(evt.target)) {
          evt.preventDefault();
          return;
        }
      }

      if (evt.key === 'BrowserBack') {
        evt.preventDefault();
        if (canUseSideHistoryNavRef.current) {
          handleGoBackRef.current();
        }
        return;
      }

      if (evt.key === 'BrowserForward') {
        evt.preventDefault();
        if (canUseSideHistoryNavRef.current) {
          handleGoForwardRef.current();
        }
        return;
      }

      if (
        evt.altKey &&
        !evt.ctrlKey &&
        !evt.metaKey &&
        !evt.shiftKey &&
        (evt.key === 'ArrowLeft' || evt.key === 'ArrowRight')
      ) {
        evt.preventDefault();
        if (!isEditableTarget(evt.target) && canUseSideHistoryNavRef.current) {
          if (evt.key === 'ArrowLeft') {
            handleGoBackRef.current();
          } else {
            handleGoForwardRef.current();
          }
        }
        return;
      }

      const lower = evt.key.toLowerCase();
      const ctrlOrMeta = evt.ctrlKey || evt.metaKey;
      if (
        evt.key === 'F5' ||
        (ctrlOrMeta && (lower === 'r' || lower === 'p' || lower === 'f'))
      ) {
        evt.preventDefault();
      }
    };

    const handleContextMenu = (evt: globalThis.MouseEvent) => {
      const selected = window.getSelection()?.toString().trim() ?? '';
      if (selected.length > 0 || isSelectableTarget(evt.target)) {
        return;
      }
      evt.preventDefault();
    };

    window.addEventListener('mousedown', handleMouseSideButton, true);
    window.addEventListener('mouseup', handleMouseSideButton, true);
    window.addEventListener('auxclick', handleMouseSideButton, true);
    window.addEventListener('blur', handleWindowBlur);
    window.addEventListener('keydown', handleKeyDown, true);
    window.addEventListener('contextmenu', handleContextMenu);
    return () => {
      for (const timer of auxSuppressTimers.values()) {
        window.clearTimeout(timer);
      }
      auxSuppressTimers.clear();
      window.removeEventListener('mousedown', handleMouseSideButton, true);
      window.removeEventListener('mouseup', handleMouseSideButton, true);
      window.removeEventListener('auxclick', handleMouseSideButton, true);
      window.removeEventListener('blur', handleWindowBlur);
      window.removeEventListener('keydown', handleKeyDown, true);
      window.removeEventListener('contextmenu', handleContextMenu);
    };
  }, []);

  const initialRoute = useMemo(() => parseLocationRoute(), []);
  const windowMode = windowModeOverride ?? initialRoute.windowMode;

  useLayoutEffect(() => {
    if (typeof document === 'undefined') return undefined;
    const isOverlay =
      windowMode === 'dictation_hud' ||
      windowMode === 'tray_popover' ||
      windowMode === 'permission_guide' ||
      windowMode === 'confirm_overlay' ||
      windowMode === 'reply_toast';
    if (isOverlay) {
      document.documentElement.dataset.overlayWindow = 'true';
      document.documentElement.dataset.overlayTransparency =
        snapshot.desktopSettings?.overlayTransparency ?? 'auto';
    } else {
      delete document.documentElement.dataset.overlayWindow;
      delete document.documentElement.dataset.overlayTransparency;
    }
    return () => {
      delete document.documentElement.dataset.overlayWindow;
      delete document.documentElement.dataset.overlayTransparency;
    };
  }, [snapshot.desktopSettings?.overlayTransparency, windowMode]);

  // Sidebar Search, Collapse, Mobile Drawer & Topbar State Inspector Drawer (collapsed by default)
  const [searchQuery, setSearchQuery] = useState('');
  const [oobeLocallyDismissed, setOobeLocallyDismissed] = useState(false);
  const prevOobeShowOnLaunchRef = useRef<boolean>(snapshot.oobe.showOnLaunch);
  useEffect(() => {
    const prev = prevOobeShowOnLaunchRef.current;
    prevOobeShowOnLaunchRef.current = snapshot.oobe.showOnLaunch;
    if (!prev && snapshot.oobe.showOnLaunch) {
      setOobeLocallyDismissed(false);
    }
  }, [snapshot.oobe.showOnLaunch]);
  const [collapsedGroups, setCollapsedGroups] = useState<Partial<Record<NavGroupId, boolean>>>({});
  const [mobileSidebarOpen, setMobileSidebarOpen] = useState(false);
  const [inspectorOpen, setInspectorOpen] = useState(false);
  const topbarRef = useRef<HTMLElement | null>(null);
  const [isPageHidden, setIsPageHidden] = useState<boolean>(
    () => typeof document !== 'undefined' && document.visibilityState === 'hidden',
  );
  const hudPhaseRef = useRef<string>('hidden-armed');
  const [sidebarActivity, setSidebarActivity] = useState<ReplyToastPayload | null>(null);
  const [pendingChatConvId, setPendingChatConvId] = useState<string | null>(null);
  const activeScreenRef = useRef<ScreenId>(snapshot.activeScreen);
  const sidebarStreamAccumRef = useRef<Map<string, { text: string; lastTool: string | null }>>(
    new Map(),
  );
  const [workspaceSetup, setWorkspaceSetup] = useState<{
    readonly active: boolean;
    readonly paused: boolean;
    readonly pausedStage: 'provisioning' | 'starting' | 'installing-plugin' | null;
    readonly installWhisper: boolean;
    readonly error: string | null;
    readonly completedAt: number | null;
    readonly dismissed: boolean;
  }>({
    active: false,
    paused: false,
    pausedStage: null,
    installWhisper: true,
    error: null,
    completedAt: null,
    dismissed: false,
  });
  const handleGoBackRef = useRef<() => void>(() => undefined);
  const handleGoForwardRef = useRef<() => void>(() => undefined);
  const canUseSideHistoryNavRef = useRef<boolean>(false);
  const lastDomSideNavAtRef = useRef<{ back: number; forward: number }>({
    back: -10_000,
    forward: -10_000,
  });
  const lastNativeSideNavAtRef = useRef<{ back: number; forward: number }>({
    back: -10_000,
    forward: -10_000,
  });
  const workspaceChainRef = useRef<{ startedVm: boolean; startedWhisper: boolean }>({
    startedVm: false,
    startedWhisper: false,
  });
  const resumingWorkspaceRef = useRef<boolean>(false);
  const localResumeHandledRef = useRef<boolean>(false);
  const dictationShortcutRef = useRef<{
    recording: boolean;
    modeWhenStarted: 'hold' | 'locked' | null;
    inPracticeSandbox: boolean;
    heldSinceMs: number;
    lastTapMs: number;
  }>({
    recording: false,
    modeWhenStarted: null,
    inPracticeSandbox: false,
    heldSinceMs: 0,
    lastTapMs: 0,
  });

  // Toast Stack (bounded to 3 visible items) & Global Runtime Confirmation Sheet
  const toastSeqRef = useRef(0);
  const nextToastId = useCallback((prefix: string) => {
    toastSeqRef.current += 1;
    return `${prefix}-${Date.now()}-${toastSeqRef.current}`;
  }, []);
  const [toastStack, setToastStack] = useState<readonly ToastMessage[]>([]);
  const [globalConfirm, setGlobalConfirm] = useState<RuntimeConfirmRequest | null>(null);

  // 20-Entry Back/Forward Navigation History Stack
  const initialScreen = sanitizeNavigableScreen(
    initialScreenOverride ?? initialRoute.screen ?? snapshot.activeScreen,
  );
  const initialState =
    initialStateOverride ??
    (initialRoute.screen && initialRoute.state
      ? initialRoute.state
      : snapshot.activeStates[initialScreen]);

  const [historyState, setHistoryState] = useState<{
    readonly entries: readonly NavHistoryEntry[];
    readonly cursor: number;
  }>(() => ({
    entries: [{ screen: initialScreen, state: initialState }],
    cursor: 0,
  }));

  const skipHistorySyncRef = useRef<NavHistoryEntry | null>(null);
  const navButtonRefs = useRef<Partial<Record<ScreenId, HTMLButtonElement | null>>>({});

  // Apply URL deep-link / initial route on mount & listen for hashchange/popstate
  useEffect(() => {
    const applyRoute = (route: ParsedLocationRoute) => {
      if (route.locale) {
        setLocaleLocal(route.locale);
        void runAction((b) => b.setLocale(route.locale as SupportedLocale));
      }
      if (route.screen && windowMode === 'main') {
        const targetScreen = sanitizeNavigableScreen(route.screen);
        const targetState = targetScreen === route.screen ? route.state : undefined;
        void runAction((b) => b.navigate(targetScreen, targetState));
      }
    };

    if (initialScreenOverride || initialStateOverride) {
      const targetScreen = sanitizeNavigableScreen(initialScreenOverride ?? snapshot.activeScreen);
      if (
        targetScreen !== snapshot.activeScreen ||
        (initialStateOverride && initialStateOverride !== snapshot.activeStates[targetScreen])
      ) {
        void runAction((b) => b.navigate(targetScreen, initialStateOverride));
      }
    } else if (initialRoute.screen || initialRoute.locale) {
      applyRoute(initialRoute);
    }

    const onUrlChange = () => {
      applyRoute(parseLocationRoute());
    };
    window.addEventListener('hashchange', onUrlChange);
    window.addEventListener('popstate', onUrlChange);
    return () => {
      window.removeEventListener('hashchange', onUrlChange);
      window.removeEventListener('popstate', onUrlChange);
    };
    // Intentionally run once on mount + attach listeners
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Sync Locale / Theme / Motion from AppSnapshot & system://appearance-changed events
  useEffect(() => {
    setLocaleLocal(snapshot.locale);
  }, [snapshot.locale, setLocaleLocal]);

  useEffect(() => {
    setThemeModeLocal(snapshot.themeMode);
  }, [snapshot.themeMode, setThemeModeLocal]);

  useEffect(() => {
    return bridge.subscribe('system://appearance-changed', (evt) => {
      if (evt.locale) {
        setLocaleLocal(evt.locale);
      }
      if (evt.themeMode) {
        setThemeModeLocal(evt.themeMode);
      }
      if (evt.reducedMotion !== undefined) {
        setMotionPrefLocal(evt.reducedMotion ? 'reduce' : 'system');
      }
    });
  }, [bridge, setLocaleLocal, setThemeModeLocal, setMotionPrefLocal]);

  const autoFetchedModelProvidersRef = useRef<Set<string>>(new Set());

  // Eagerly discover models for already-connected providers on app startup (never for unconfigured cloud providers)
  useEffect(() => {
    if (windowMode !== 'main') return;
    const activeId = snapshot.models.activeProviderId;
    if (
      !activeId ||
      snapshot.models.availableModels.length > 0 ||
      snapshot.models.modelsFetchError ||
      autoFetchedModelProvidersRef.current.has(activeId)
    ) {
      return;
    }
    const activeAcc = snapshot.models.accounts.find((a) => a.id === activeId);
    const canAutoFetch = Boolean(
      activeAcc && (activeAcc.connected || activeAcc.authMethod === 'local-loopback'),
    );
    if (!canAutoFetch) return;
    autoFetchedModelProvidersRef.current.add(activeId);
    void runAction((b) => b.fetchProviderModels(activeId)).catch(() => undefined);
  }, [
    windowMode,
    snapshot.models.activeProviderId,
    snapshot.models.accounts,
    snapshot.models.availableModels.length,
    snapshot.models.modelsFetchError,
    runAction,
  ]);

  useEffect(() => {
    const parseMouseNavDirection = (payload: unknown): 'back' | 'forward' | null => {
      if (typeof payload === 'string') {
        const lower = payload.trim().toLowerCase();
        if (lower === 'back' || lower === 'forward') return lower;
        return null;
      }
      if (payload && typeof payload === 'object') {
        const rec = payload as Record<string, unknown>;
        const raw = rec.direction ?? rec.action ?? rec.nav;
        if (typeof raw === 'string') {
          const lower = raw.trim().toLowerCase();
          if (lower === 'back' || lower === 'forward') return lower;
        }
        if (rec.button === 8 || rec.button === 3) return 'back';
        if (rec.button === 9 || rec.button === 4) return 'forward';
      }
      return null;
    };

    type SubscribeAny = (event: string, handler: (payload: unknown) => void) => () => void;
    const subscribeAny = bridge.subscribe.bind(bridge) as unknown as SubscribeAny;
    return subscribeAny('app://mouse-nav', (payload) => {
      if (!canUseSideHistoryNavRef.current) return;
      const dir = parseMouseNavDirection(payload);
      if (!dir) return;
      const now = Date.now();
      const domDelta = now - lastDomSideNavAtRef.current[dir];
      if (domDelta >= 0 && domDelta < 120) {
        return;
      }
      lastNativeSideNavAtRef.current[dir] = now;
      if (dir === 'back') {
        handleGoBackRef.current();
      } else {
        handleGoForwardRef.current();
      }
    });
  }, [bridge]);

  // Sync 20-entry navigation history whenever active screen or active state changes
  const activeScreen = sanitizeNavigableScreen(snapshot.activeScreen);
  const activeState = snapshot.activeStates[activeScreen];

  useEffect(() => {
    if (windowMode !== 'main') return;
    const pendingSkip = skipHistorySyncRef.current;
    if (pendingSkip && pendingSkip.screen === activeScreen && pendingSkip.state === activeState) {
      skipHistorySyncRef.current = null;
      return;
    }

    setHistoryState((prev) => {
      const current = prev.entries[prev.cursor];
      if (current && current.screen === activeScreen && current.state === activeState) {
        return prev;
      }
      const truncated = prev.entries.slice(0, prev.cursor + 1);
      const nextRaw = [...truncated, { screen: activeScreen, state: activeState }];
      const capped = nextRaw.length > MAX_HISTORY_ENTRIES ? nextRaw.slice(-MAX_HISTORY_ENTRIES) : nextRaw;
      return {
        entries: capped,
        cursor: capped.length - 1,
      };
    });
  }, [activeScreen, activeState, windowMode]);

  // Reset scroll offset on screen navigation so the sticky topbar never clips newly opened screens
  useEffect(() => {
    if (windowMode !== 'main' || typeof window === 'undefined') return;
    if (
      (window.scrollY !== 0 || window.scrollX !== 0) &&
      typeof window.scrollTo === 'function'
    ) {
      window.scrollTo({ top: 0, left: 0, behavior: 'auto' });
    }
    document.documentElement.scrollTop = 0;
    document.body.scrollTop = 0;
    const el = topbarRef.current;
    if (el) {
      el.classList.remove('is-scrolled');
      el.setAttribute('data-scrolled', 'false');
    }
  }, [activeScreen, windowMode]);

  // Sticky top bar scroll state via direct ref mutation in rAF (zero React re-renders on scroll)
  useEffect(() => {
    if (windowMode !== 'main' || typeof window === 'undefined') return undefined;
    let rafId = 0;
    let prevScrolled: boolean | null = null;

    const applyScrolled = () => {
      rafId = 0;
      const scrolled = window.scrollY > 12;
      if (scrolled === prevScrolled) return;
      prevScrolled = scrolled;
      const el = topbarRef.current;
      if (!el) return;
      el.classList.toggle('is-scrolled', scrolled);
      el.setAttribute('data-scrolled', scrolled ? 'true' : 'false');
    };

    const onScroll = () => {
      if (rafId !== 0) return;
      rafId = window.requestAnimationFrame(applyScrolled);
    };

    applyScrolled();
    window.addEventListener('scroll', onScroll, { passive: true });
    return () => {
      if (rafId !== 0) {
        window.cancelAnimationFrame(rafId);
      }
      window.removeEventListener('scroll', onScroll);
    };
  }, [windowMode]);

  // Keep in-app dictation shortcut state synced (reactive UI lives in SidebarStatusFooter to avoid 30Hz root re-renders)
  useEffect(() => {
    if (windowMode !== 'main') return undefined;

    const unsubHud = bridge.subscribe('dictation://hud-state', (evt) => {
      hudPhaseRef.current = evt.phase;
      if (evt.phase === 'listening') {
        dictationShortcutRef.current.recording = true;
      } else {
        dictationShortcutRef.current.recording = false;
        dictationShortcutRef.current.modeWhenStarted = null;
      }
    });

    return () => {
      unsubHud();
    };
  }, [bridge, windowMode]);

  // Keep activeScreenRef fresh and clear in-app sidebar activity once user enters Chat
  useEffect(() => {
    activeScreenRef.current = snapshot.activeScreen;
    if (snapshot.activeScreen === 'screen-chat') {
      setSidebarActivity(null);
    }
  }, [snapshot.activeScreen]);

  // Listen for AI replies completed while the app is open on a non-chat screen
  useEffect(() => {
    if (windowMode !== 'main') return undefined;
    let mounted = true;

    const pushActivity = (payload: ReplyToastPayload) => {
      if (!mounted) return;
      if (activeScreenRef.current === 'screen-chat') return;
      const cleanPreview = payload.preview.trim();
      if (!cleanPreview) return;
      setSidebarActivity(payload);
    };

    const handleStreamEvt = (raw: unknown) => {
      if (activeScreenRef.current === 'screen-chat') return;
      if (!raw || typeof raw !== 'object') return;
      const rec = raw as Record<string, unknown>;
      const rawConvId = rec.conversationId ?? rec.conversation_id;
      const convId = typeof rawConvId === 'string' ? rawConvId.trim() : '';
      if (!convId) return;
      const delta = typeof rec.delta === 'string' ? rec.delta : '';
      const fullText = typeof rec.fullText === 'string' ? rec.fullText : undefined;
      const done = Boolean(rec.done);
      const cancelled = Boolean(rec.cancelled);
      const hasErr = Boolean(rec.error);
      const toolObj = (rec.toolInvocation ?? rec.tool_invocation) as
        | { readonly displayName?: string; readonly toolName?: string; readonly summary?: string }
        | undefined;
      const toolLabel =
        toolObj && typeof toolObj === 'object'
          ? (toolObj.displayName || toolObj.toolName || '').trim() || null
          : null;

      const cur = sidebarStreamAccumRef.current.get(convId) ?? { text: '', lastTool: null };
      if (!done) {
        const nextText = (fullText ?? cur.text + delta).slice(0, 300);
        sidebarStreamAccumRef.current.set(convId, {
          text: nextText,
          lastTool: toolLabel ?? cur.lastTool,
        });
        if (sidebarStreamAccumRef.current.size > 32) {
          const oldestKey = sidebarStreamAccumRef.current.keys().next().value;
          if (oldestKey !== undefined) {
            sidebarStreamAccumRef.current.delete(oldestKey);
          }
        }
        return;
      }

      sidebarStreamAccumRef.current.delete(convId);
      if (cancelled || hasErr) return;
      const rawText = (fullText ?? cur.text + delta)
        .replace(/[#*`]/g, '')
        .replace(/\s+/g, ' ')
        .trim();
      const previewText =
        rawText.length > 140
          ? `${rawText.slice(0, 139).trimEnd()}…`
          : rawText || (toolLabel ?? cur.lastTool ?? '');
      if (!previewText) return;
      const title =
        typeof rec.title === 'string' && rec.title.trim() ? rec.title.trim() : 'Dictator';
      pushActivity({
        conversationId: convId,
        title,
        preview: previewText,
        timestampMs: Date.now(),
      });
    };

    const unsubStream = bridge.onChatStream
      ? bridge.onChatStream(handleStreamEvt)
      : bridge.subscribe('dictator-liberated://chat-stream', handleStreamEvt);

    let unlistenActivity: (() => void) | null = null;
    if (isTauriRuntime()) {
      void import('@tauri-apps/api/event')
        .then(({ listen }) =>
          listen<ReplyToastPayload>('dictator-liberated://chat-reply-activity', (evt) => {
            if (typeof evt.payload.conversationId === 'string') {
              pushActivity(evt.payload);
            }
          }),
        )
        .then((fn) => {
          if (mounted) {
            unlistenActivity = fn;
          } else {
            fn();
          }
        })
        .catch(() => undefined);
    }

    return () => {
      mounted = false;
      unsubStream();
      unlistenActivity?.();
      sidebarStreamAccumRef.current.clear();
    };
  }, [bridge, windowMode]);

  // Focused in-app global shortcut listener matching snapshot.dictation.shortcut
  useEffect(() => {
    if (windowMode !== 'main' || typeof window === 'undefined' || typeof document === 'undefined') {
      return undefined;
    }

    const binding = snapshot.dictation.shortcut;
    const shortcutMode = snapshot.dictation.shortcutMode;
    const cancelKey = normalizeShortcutKey(snapshot.dictation.cancelKey || 'Escape');
    const deviceUid = snapshot.dictation.inputDeviceId || null;
    const bridgeExt = bridge as unknown as BridgeWithVisibility;
    const vmReady = snapshot.vm.phase === 'Ready';
    const speechEngineInstalled = snapshot.dictation.whisperInstalled;

    const isPracticeTarget = (target: EventTarget | null): boolean =>
      target instanceof HTMLElement &&
      Boolean(target.closest('[data-practice-sandbox="true"], [data-testid*="practice"]'));

    const triggerStart = (modeStarted: 'hold' | 'locked', inPractice: boolean) => {
      if (!vmReady) {
        pushToast({
          id: nextToastId('dictation-vm-needed'),
          tone: 'warning',
          text: tr.t('dictation.requiresVmHint'),
        });
        return;
      }
      if (!speechEngineInstalled) {
        pushToast({
          id: nextToastId('dictation-whisper-needed'),
          tone: 'warning',
          text: tr.t('dictation.requiresWhisperHint'),
        });
        return;
      }
      dictationShortcutRef.current.recording = true;
      dictationShortcutRef.current.modeWhenStarted = modeStarted;
      dictationShortcutRef.current.inPracticeSandbox = inPractice;
      const insertTextArg = inPractice ? true : undefined;
      if (typeof bridgeExt.startLiveDictation === 'function') {
        void Promise.resolve(bridgeExt.startLiveDictation(deviceUid, insertTextArg)).catch(
          () => undefined,
        );
      }
    };

    const triggerStop = (cancelled = false) => {
      const wasPractice = dictationShortcutRef.current.inPracticeSandbox;
      dictationShortcutRef.current.recording = false;
      dictationShortcutRef.current.modeWhenStarted = null;
      dictationShortcutRef.current.inPracticeSandbox = false;
      const insertTextArg = cancelled ? false : wasPractice ? true : undefined;
      if (typeof bridgeExt.stopLiveDictation === 'function') {
        void Promise.resolve(bridgeExt.stopLiveDictation(insertTextArg)).catch(() => undefined);
      }
    };

    const canInterceptTarget = (target: EventTarget | null): boolean => {
      if (
        document.querySelector(
          '[data-shortcut-recorder="true"], [data-testid="shortcut-recorder"] [aria-pressed="true"]',
        )
      ) {
        return false;
      }
      if (!(target instanceof HTMLElement)) return true;
      const inEditable =
        target.isContentEditable || target.tagName === 'INPUT' || target.tagName === 'TEXTAREA';
      if (!inEditable) return true;
      const inPracticeSandbox = Boolean(
        target.closest(
          '[data-practice-sandbox="true"], [data-testid*="practice"]',
        ),
      );
      if (inPracticeSandbox) return true;
      // Inside normal <input>/<textarea>: ignore plain character keys without modifiers,
      // while allowing modifier combos, modifier-only shortcuts, and function keys.
      if (
        !binding.isModifierOnly &&
        binding.modifiers.length === 0 &&
        !isFunctionShortcutKey(binding.key)
      ) {
        return false;
      }
      return true;
    };

    const onKeyDown = (evt: globalThis.KeyboardEvent) => {
      if (evt.repeat) return;
      if (!snapshot.dictation.enabled && snapshot.activeScreen !== 'screen-onboarding') return;

      const state = dictationShortcutRef.current;
      if (
        state.recording &&
        normalizeShortcutKey(evt.key) === cancelKey &&
        !document.querySelector(
          '[data-shortcut-recorder="true"], [data-testid="shortcut-recorder"] [aria-pressed="true"]',
        )
      ) {
        evt.preventDefault();
        evt.stopPropagation();
        dictationShortcutRef.current.recording = false;
        dictationShortcutRef.current.modeWhenStarted = null;
        if (typeof bridgeExt.cancelLiveDictation === 'function') {
          void Promise.resolve(bridgeExt.cancelLiveDictation()).catch(() => undefined);
        } else {
          triggerStop(true);
        }
        return;
      }

      if (!canInterceptTarget(evt.target)) return;

      if (!matchesShortcutBinding(evt, binding)) return;
      if (typeof bridgeExt.startLiveDictation !== 'function') return;

      evt.preventDefault();
      const now = Date.now();
      const inPractice = isPracticeTarget(evt.target);

      if (shortcutMode === 'Tap') {
        if (state.recording) {
          triggerStop(false);
        } else {
          triggerStart('locked', inPractice);
        }
        return;
      }

      if (shortcutMode === 'Hold') {
        if (!state.recording) {
          state.heldSinceMs = now;
          triggerStart('hold', inPractice);
        }
        return;
      }

      if (shortcutMode === 'DoubleTap') {
        if (state.recording && state.modeWhenStarted === 'locked') {
          triggerStop(false);
        } else if (now - state.lastTapMs <= 380) {
          state.lastTapMs = 0;
          triggerStart('locked', inPractice);
        } else {
          state.lastTapMs = now;
        }
        return;
      }

      // HoldOrDoubleTap
      if (state.recording && state.modeWhenStarted === 'locked') {
        triggerStop(false);
      } else if (now - state.lastTapMs <= 380) {
        state.lastTapMs = 0;
        triggerStart('locked', inPractice);
      } else if (!state.recording) {
        state.heldSinceMs = now;
        state.lastTapMs = now;
        triggerStart('hold', inPractice);
      }
    };

    const onKeyUp = (evt: globalThis.KeyboardEvent) => {
      const state = dictationShortcutRef.current;
      if (!state.recording || state.modeWhenStarted !== 'hold') return;
      if (normalizeShortcutKey(evt.key) !== binding.key) return;
      triggerStop(false);
    };

    window.addEventListener('keydown', onKeyDown);
    window.addEventListener('keyup', onKeyUp);
    return () => {
      window.removeEventListener('keydown', onKeyDown);
      window.removeEventListener('keyup', onKeyUp);
    };
  }, [
    bridge,
    windowMode,
    snapshot.activeScreen,
    snapshot.dictation.enabled,
    snapshot.dictation.shortcut,
    snapshot.dictation.shortcutMode,
    snapshot.dictation.cancelKey,
    snapshot.dictation.inputDeviceId,
    snapshot.dictation.whisperInstalled,
    snapshot.vm.phase,
    tr,
    pushToast,
    nextToastId,
  ]);

  // Visibility-Gated Timers, Hidden/Unfocused CSS Animation Pause & Host Window Visibility Sync (NORM-688 / BUG-04)
  useEffect(() => {
    let wasHidden = isWindowHidden();
    let wasBackgrounded = isWindowBackgrounded();
    let mounted = true;
    let unlistenWindowVisibility: (() => void) | null = null;

    const syncVisibility = () => {
      const hidden = isWindowHidden();
      const backgrounded = isWindowBackgrounded();
      const visible = !hidden;
      setIsPageHidden(backgrounded);
      if (typeof document !== 'undefined') {
        document.documentElement.classList.toggle('app-hidden', backgrounded);
      }
      notifyWindowVisibility(bridge, visible);
      if ((wasHidden && visible) || (wasBackgrounded && !backgrounded)) {
        void bridge.getSnapshot();
      }
      wasHidden = hidden;
      wasBackgrounded = backgrounded;
    };

    const handleBlur = () => {
      setBrowserWindowFocused(false);
      syncVisibility();
    };

    const handleFocus = () => {
      setBrowserWindowFocused(true);
      syncVisibility();
    };

    syncVisibility();
    if (typeof document !== 'undefined') {
      document.addEventListener('visibilitychange', syncVisibility);
    }
    if (typeof window !== 'undefined') {
      window.addEventListener('blur', handleBlur);
      window.addEventListener('focus', handleFocus);
    }

    if (isTauriRuntime()) {
      void import('@tauri-apps/api/event')
        .then(({ listen }) =>
          listen<{ visible?: boolean; focused?: boolean }>('window-visibility', (event) => {
            if (!mounted) return;
            const payload = event.payload ?? {};
            setTauriWindowVisibility(payload.visible ?? true, payload.focused ?? true);
            syncVisibility();
          }),
        )
        .then((unsub) => {
          if (!mounted) {
            unsub();
          } else {
            unlistenWindowVisibility = unsub;
          }
        })
        .catch(() => undefined);
    }

    return () => {
      mounted = false;
      void Promise.resolve(unlistenWindowVisibility?.()).catch(() => undefined);
      if (typeof document !== 'undefined') {
        document.removeEventListener('visibilitychange', syncVisibility);
        document.documentElement.classList.remove('app-hidden');
      }
      if (typeof window !== 'undefined') {
        window.removeEventListener('blur', handleBlur);
        window.removeEventListener('focus', handleFocus);
      }
      resetWindowVisibilityState();
    };
  }, [bridge]);

  const whisperInstalling =
    snapshot.plugins.activeInstall?.addonId === 'whisper' &&
    (snapshot.vm.phase === 'Ready' || snapshot.vm.phase === 'InstallingPlugin');
  const whisperAddon = useMemo(
    () => snapshot.plugins.vmAddons.find((a) => a.id === 'whisper'),
    [snapshot.plugins.vmAddons],
  );
  const whisperInstalled = isComponentStrictlyInstalled(
    whisperAddon,
    snapshot.dictation.whisperInstalled,
  );
  const desktopAddon = useMemo(
    () => snapshot.plugins.vmAddons.find((a) => a.id === 'desktop'),
    [snapshot.plugins.vmAddons],
  );
  const desktopStrictlyInstalled = isComponentStrictlyInstalled(
    desktopAddon,
    snapshot.vm.desktopInstalled,
  );
  const workspaceLastError = useMemo(
    () => extractWorkspaceErrorFromSnapshot(snapshot),
    [snapshot],
  );
  const failedAddons = useMemo(
    () =>
      snapshot.plugins.vmAddons.filter(
        (a) => !a.installed && Boolean(a.backoffNote && a.backoffNote.trim().length > 0),
      ),
    [snapshot.plugins.vmAddons],
  );
  const primaryFailedAddon = useMemo(() => {
    const first = failedAddons[0];
    if (!first || !first.backoffNote) return null;
    return {
      id: first.id,
      name: first.name,
      error: first.backoffNote,
      attempts: first.failureAttempts,
    };
  }, [failedAddons]);

  const isWorkspaceSetupPaused =
    Boolean(snapshot.provisioning.paused) || workspaceSetup.paused;
  const prevSnapshotPausedRef = useRef<boolean>(Boolean(snapshot.provisioning.paused));

  useEffect(() => {
    const snapPaused = Boolean(snapshot.provisioning.paused);
    if (snapPaused && !prevSnapshotPausedRef.current) {
      localResumeHandledRef.current = false;
      setWorkspaceSetup((prev) => ({
        ...prev,
        active: false,
        paused: true,
        pausedStage: snapshot.provisioning.pausedStage ?? prev.pausedStage ?? 'provisioning',
        dismissed: false,
      }));
    } else if (!snapPaused && prevSnapshotPausedRef.current) {
      if (localResumeHandledRef.current) {
        localResumeHandledRef.current = false;
      } else {
        workspaceChainRef.current = { startedVm: false, startedWhisper: false };
      }
      setWorkspaceSetup((prev) => ({
        ...prev,
        active: true,
        paused: false,
        pausedStage: null,
        error: null,
        dismissed: false,
      }));
    }
    prevSnapshotPausedRef.current = snapPaused;
  }, [snapshot.provisioning.paused, snapshot.provisioning.pausedStage]);

  const handleStartWorkspaceSetup = useCallback(
    async (installWhisper: boolean) => {
      workspaceChainRef.current = { startedVm: false, startedWhisper: false };
      setWorkspaceSetup({
        active: true,
        paused: false,
        pausedStage: null,
        installWhisper,
        error: null,
        completedAt: null,
        dismissed: false,
      });

      const phase = snapshot.vm.phase;
      try {
        if (isWorkspaceSetupPaused) {
          await runAction((b) =>
            typeof b.resumeWorkspaceSetup === 'function'
              ? b.resumeWorkspaceSetup()
              : Promise.resolve(snapshot),
          );
        }
        if (phase === 'NotProvisioned' || phase === 'Failed') {
          await runAction((b) => b.startProvisioning());
        } else if (phase === 'Stopped') {
          workspaceChainRef.current.startedVm = true;
          await runAction((b) => b.startVm());
        } else if (phase === 'Ready') {
          if (installWhisper && !whisperInstalled) {
            workspaceChainRef.current.startedWhisper = true;
            await runAction((b) => b.installPlugin('whisper'));
          } else {
            setWorkspaceSetup({
              active: false,
              paused: false,
              pausedStage: null,
              installWhisper,
              error: null,
              completedAt: Date.now(),
              dismissed: false,
            });
          }
        }
      } catch (err: unknown) {
        const msg = err instanceof Error ? err.message : String(err);
        setWorkspaceSetup((prev) => ({
          ...prev,
          active: false,
          paused: false,
          error: msg || 'Workspace setup failed',
        }));
      }
    },
    [isWorkspaceSetupPaused, snapshot, whisperInstalled, runAction],
  );

  const handlePauseWorkspaceSetup = useCallback(async () => {
    const inferredStage: 'provisioning' | 'starting' | 'installing-plugin' =
      whisperInstalling || snapshot.vm.phase === 'InstallingPlugin'
        ? 'installing-plugin'
        : snapshot.vm.phase === 'Starting'
          ? 'starting'
          : 'provisioning';

    setWorkspaceSetup((prev) => ({
      ...prev,
      active: false,
      paused: true,
      pausedStage: snapshot.provisioning.pausedStage ?? inferredStage,
      error: null,
      dismissed: false,
    }));

    try {
      await runAction((b) =>
        typeof b.pauseWorkspaceSetup === 'function'
          ? b.pauseWorkspaceSetup()
          : Promise.resolve(snapshot),
      );
      pushToast({
        id: nextToastId('workspace-paused'),
        tone: 'info',
        text: tr.t('workspacePill.pausedHint'),
      });
    } catch (err: unknown) {
      const msg = err instanceof Error ? err.message : String(err);
      pushToast({
        id: nextToastId('pause-err'),
        tone: 'warning',
        text: msg || 'Could not pause workspace setup',
      });
    }
  }, [
    nextToastId,
    pushToast,
    runAction,
    snapshot,
    tr,
    whisperInstalling,
  ]);

  const handleResumeWorkspaceSetup = useCallback(async () => {
    if (resumingWorkspaceRef.current) return;
    resumingWorkspaceRef.current = true;
    localResumeHandledRef.current = prevSnapshotPausedRef.current || Boolean(snapshot.provisioning.paused);
    const stageToResume =
      snapshot.provisioning.pausedStage ?? workspaceSetup.pausedStage ?? 'provisioning';
    workspaceChainRef.current = { startedVm: false, startedWhisper: false };
    setWorkspaceSetup((prev) => ({
      ...prev,
      active: true,
      paused: false,
      pausedStage: null,
      error: null,
      dismissed: false,
    }));

    try {
      const nextSnap = await runAction((b) =>
        typeof b.resumeWorkspaceSetup === 'function'
          ? b.resumeWorkspaceSetup()
          : Promise.resolve(snapshot),
      );
      pushToast({
        id: nextToastId('workspace-resumed'),
        tone: 'info',
        text: tr.t('toast.vmStarted'),
      });
      const nextPhase = nextSnap.vm.phase;
      if (
        (nextPhase === 'NotProvisioned' || nextPhase === 'Failed') &&
        !nextSnap.provisioning.active &&
        stageToResume === 'provisioning'
      ) {
        resumingWorkspaceRef.current = false;
        await runAction((b) => b.startProvisioning());
      } else if (nextPhase === 'Stopped' && !nextSnap.provisioning.active) {
        workspaceChainRef.current.startedVm = true;
        resumingWorkspaceRef.current = false;
        await runAction((b) => b.startVm());
      } else if (
        nextPhase === 'Ready' &&
        workspaceSetup.installWhisper &&
        !whisperInstalled &&
        !nextSnap.plugins.activeInstall
      ) {
        workspaceChainRef.current.startedWhisper = true;
        resumingWorkspaceRef.current = false;
        await runAction((b) => b.installPlugin('whisper'));
      } else {
        resumingWorkspaceRef.current = false;
      }
    } catch (err: unknown) {
      resumingWorkspaceRef.current = false;
      localResumeHandledRef.current = false;
      const msg = err instanceof Error ? err.message : String(err);
      setWorkspaceSetup((prev) => ({
        ...prev,
        active: false,
        paused: false,
        error: msg || 'Failed to resume workspace setup',
      }));
    } finally {
      resumingWorkspaceRef.current = false;
    }
  }, [
    runAction,
    snapshot,
    whisperInstalled,
    workspaceSetup.installWhisper,
    workspaceSetup.pausedStage,
  ]);

  // Automatic background workspace setup chain: Provisioning -> Stopped -> startVm -> Ready -> installPlugin('whisper') -> Done
  useEffect(() => {
    if (!workspaceSetup.active || isWorkspaceSetupPaused || resumingWorkspaceRef.current) return;
    const phase = snapshot.vm.phase;

    if (phase === 'Failed') {
      setWorkspaceSetup((prev) => ({
        ...prev,
        active: false,
        paused: false,
        error: workspaceLastError ?? 'Workspace setup failed. Retry to continue.',
        dismissed: false,
      }));
      return;
    }

    if (phase === 'Stopped' && !snapshot.provisioning.active && !workspaceChainRef.current.startedVm) {
      workspaceChainRef.current.startedVm = true;
      void runAction((b) => b.startVm()).catch((err: unknown) => {
        const msg = err instanceof Error ? err.message : String(err);
        setWorkspaceSetup((prev) => ({
          ...prev,
          active: false,
          error: msg || 'Failed to start workspace',
        }));
      });
      return;
    }

    if (phase === 'Ready') {
      if (workspaceSetup.installWhisper && !whisperInstalled) {
        const whisperInstallActive =
          whisperInstalling || snapshot.plugins.activeInstall?.addonId === 'whisper';
        if (!whisperInstallActive && !workspaceChainRef.current.startedWhisper) {
          workspaceChainRef.current.startedWhisper = true;
          void runAction((b) => b.installPlugin('whisper')).catch((err: unknown) => {
            const msg = err instanceof Error ? err.message : String(err);
            setWorkspaceSetup((prev) => ({
              ...prev,
              active: false,
              error: msg || 'Failed to install Whisper',
            }));
          });
        } else if (
          !whisperInstallActive &&
          workspaceChainRef.current.startedWhisper &&
          whisperAddon?.backoffNote
        ) {
          setWorkspaceSetup((prev) => ({
            ...prev,
            active: false,
            error: whisperAddon.backoffNote,
          }));
        }
      } else {
        setWorkspaceSetup((prev) =>
          prev.active
            ? {
                ...prev,
                active: false,
                paused: false,
                pausedStage: null,
                error: null,
                completedAt: Date.now(),
              }
            : prev,
        );
      }
    }
  }, [
    workspaceSetup.active,
    workspaceSetup.installWhisper,
    isWorkspaceSetupPaused,
    snapshot.vm.phase,
    snapshot.provisioning,
    snapshot.plugins.vmAddons,
    snapshot.dictation.whisperInstalled,
    whisperInstalled,
    whisperInstalling,
    whisperAddon,
    workspaceLastError,
    runAction,
  ]);

  // Auto-un-dismiss WorkspaceSetupPill when a component download transitions into a failure
  const prevFailedKeyRef = useRef<string | null>(
    primaryFailedAddon ? `${primaryFailedAddon.id}:${primaryFailedAddon.error}` : null,
  );
  useEffect(() => {
    const nextKey = primaryFailedAddon
      ? `${primaryFailedAddon.id}:${primaryFailedAddon.error}`
      : null;
    const prevKey = prevFailedKeyRef.current;
    prevFailedKeyRef.current = nextKey;
    if (nextKey && nextKey !== prevKey) {
      setWorkspaceSetup((prev) =>
        prev.dismissed || prev.completedAt !== null
          ? { ...prev, dismissed: false, completedAt: null }
          : prev,
      );
    }
  }, [primaryFailedAddon]);

  // Auto-un-dismiss WorkspaceSetupPill when a new addon/desktop install starts
  const prevActiveInstallAddonIdRef = useRef<string | null>(
    snapshot.plugins.activeInstall?.addonId ?? null,
  );
  useEffect(() => {
    const nextAddonId = snapshot.plugins.activeInstall?.addonId ?? null;
    const prevAddonId = prevActiveInstallAddonIdRef.current;
    prevActiveInstallAddonIdRef.current = nextAddonId;
    if (prevAddonId === null && nextAddonId !== null) {
      setWorkspaceSetup((prev) =>
        prev.dismissed || prev.completedAt !== null
          ? { ...prev, dismissed: false, completedAt: null }
          : prev,
      );
    }
  }, [snapshot.plugins.activeInstall?.addonId]);

  // Auto-dismiss WorkspaceSetupPill ~4s after clean completion
  useEffect(() => {
    if (
      workspaceSetup.completedAt === null ||
      workspaceSetup.active ||
      isWorkspaceSetupPaused ||
      workspaceSetup.error !== null ||
      workspaceSetup.dismissed
    ) {
      return undefined;
    }
    const timer = window.setTimeout(() => {
      setWorkspaceSetup((prev) => ({ ...prev, dismissed: true }));
    }, 4000);
    return () => {
      window.clearTimeout(timer);
    };
  }, [
    workspaceSetup.completedAt,
    workspaceSetup.active,
    isWorkspaceSetupPaused,
    workspaceSetup.error,
    workspaceSetup.dismissed,
  ]);

  // Adaptive background poller: gentle 1200ms poll during active workspace setup (both Tauri & mock),
  // otherwise browser-preview mode polling only (Tauri mode relies on deduplicated push events).
  const isWorkspaceSetupInProgress =
    !isWorkspaceSetupPaused &&
    (workspaceSetup.active ||
      snapshot.provisioning.active ||
      snapshot.vm.phase === 'Provisioning' ||
      snapshot.vm.phase === 'Starting' ||
      snapshot.vm.phase === 'InstallingPlugin' ||
      whisperInstalling);

  const pollIntervalMs = useMemo<number | null>(() => {
    if (isPageHidden) return null;
    if (isWorkspaceSetupInProgress) {
      return 1200;
    }
    if (bridge.mode === 'tauri') return null;
    if (
      snapshot.secrets.pendingRequests.length > 0 ||
      snapshot.plugins.activeInstall !== null
    ) {
      return 1000;
    }
    if (
      windowMode === 'tray_popover' ||
      activeScreen === 'screen-tray' ||
      (activeScreen === 'screen-messaging' && activeState === 'activity-log')
    ) {
      return 1500;
    }
    if (activeScreen === 'screen-computer') {
      return 5000;
    }
    return null;
  }, [
    bridge.mode,
    isPageHidden,
    isWorkspaceSetupInProgress,
    snapshot.secrets.pendingRequests.length,
    snapshot.plugins.activeInstall,
    windowMode,
    activeScreen,
    activeState,
  ]);

  useEffect(() => {
    if (pollIntervalMs === null) return undefined;
    const timer = window.setInterval(() => {
      if (isDocumentHidden() || isWindowBackgrounded()) {
        return;
      }
      void bridge.getSnapshot();
    }, pollIntervalMs);
    return () => {
      window.clearInterval(timer);
    };
  }, [bridge, pollIntervalMs]);

  const toastDismissHandlersRef = useRef<Map<string, () => void>>(new Map());

  // Global Toast Stack synchronization
  useEffect(() => {
    if (!activeToast) return;
    setToastStack((prev) => {
      const dedupedId = prev.some((t) => t.id === activeToast.id)
        ? nextToastId(activeToast.id)
        : activeToast.id;
      const item: ToastMessage = dedupedId === activeToast.id ? activeToast : { ...activeToast, id: dedupedId };
      const next = [...prev, item];
      if (next.length > 3) {
        const evicted = next.slice(0, next.length - 3);
        for (const oldToast of evicted) {
          toastDismissHandlersRef.current.delete(oldToast.id);
        }
        return next.slice(-3);
      }
      return next;
    });
  }, [activeToast, nextToastId]);

  // Voice-to-Chat dispatch toast notifications (NORM-664)
  useEffect(() => {
    if (windowMode !== 'main') return undefined;
    const unsub = bridge.subscribe('dictator-liberated://voice-dispatched', (evt) => {
      const title = evt.title?.trim() || tr.t('nav.screen.chat');
      const queuedPos = evt.queuedPosition;
      const text =
        typeof queuedPos === 'number' && queuedPos > 0
          ? tr.t('chat.voice.queuedInChat', { title, pos: String(queuedPos) })
          : tr.t('chat.voice.sentToChat', { title });
      pushToast({
        id: nextToastId('voice-dispatched'),
        tone: 'success',
        text,
      });
    });
    return () => {
      unsub();
    };
  }, [bridge, windowMode, tr, pushToast, nextToastId]);

  const dismissStackedToast = useCallback(
    (toastId: string) => {
      setToastStack((prev) => prev.filter((t) => t.id !== toastId));
      if (activeToast?.id === toastId) {
        dismissToast();
      }
    },
    [activeToast, dismissToast],
  );

  const dismissStackedToastRef = useRef(dismissStackedToast);
  dismissStackedToastRef.current = dismissStackedToast;
  const getStableToastDismiss = useCallback((toastId: string) => {
    let handler = toastDismissHandlersRef.current.get(toastId);
    if (!handler) {
      handler = () => {
        toastDismissHandlersRef.current.delete(toastId);
        dismissStackedToastRef.current(toastId);
      };
      toastDismissHandlersRef.current.set(toastId, handler);
    }
    return handler;
  }, []);

  // Global Runtime ConfirmDialog / Inline Chat Approval Subscriptions (main window in both Tauri & mock)
  useEffect(() => {
    if (windowMode !== 'main') {
      return undefined;
    }
    const maybeGetActive = (
      bridge as unknown as {
        readonly getActiveConfirmationPrompt?: () => Promise<RuntimeConfirmRequest | null>;
      }
    ).getActiveConfirmationPrompt;
    if (typeof maybeGetActive === 'function') {
      void maybeGetActive
        .call(bridge)
        .then((existing) => {
          if (existing) {
            setGlobalConfirm(existing);
          }
        })
        .catch(() => undefined);
    }
    const unsubOpen = bridge.subscribe('confirm://prompt-opened', (req) => {
      setGlobalConfirm(req);
    });
    const unsubResolved = bridge.subscribe('confirm://prompt-resolved', () => {
      setGlobalConfirm(null);
    });
    return () => {
      unsubOpen();
      unsubResolved();
    };
  }, [bridge, windowMode]);

  // Close mobile drawer on Escape
  useEffect(() => {
    if (!mobileSidebarOpen || typeof window === 'undefined') return undefined;
    const onEsc = (evt: globalThis.KeyboardEvent) => {
      if (evt.key === 'Escape') {
        setMobileSidebarOpen(false);
      }
    };
    window.addEventListener('keydown', onEsc);
    return () => {
      window.removeEventListener('keydown', onEsc);
    };
  }, [mobileSidebarOpen]);

  // Navigation Handlers
  const navigateToScreen = useCallback(
    (screenId: ScreenId, state?: AnyScreenStateId) => {
      setMobileSidebarOpen(false);
      void runAction((b) => b.navigate(screenId, state));
    },
    [runAction],
  );

  const canGoBack = historyState.cursor > 0;
  const canGoForward = historyState.cursor < historyState.entries.length - 1;

  const handleGoBack = useCallback(() => {
    if (historyState.cursor <= 0) return;
    const nextCursor = historyState.cursor - 1;
    const target = historyState.entries[nextCursor];
    if (!target) return;
    skipHistorySyncRef.current = target;
    setHistoryState((prev) => ({ ...prev, cursor: nextCursor }));
    void runAction((b) => b.navigate(target.screen, target.state));
  }, [historyState, runAction]);

  const handleGoForward = useCallback(() => {
    if (historyState.cursor >= historyState.entries.length - 1) return;
    const nextCursor = historyState.cursor + 1;
    const target = historyState.entries[nextCursor];
    if (!target) return;
    skipHistorySyncRef.current = target;
    setHistoryState((prev) => ({ ...prev, cursor: nextCursor }));
    void runAction((b) => b.navigate(target.screen, target.state));
  }, [historyState, runAction]);

  handleGoBackRef.current = handleGoBack;
  handleGoForwardRef.current = handleGoForward;
  const showOobe = snapshot.oobe.showOnLaunch && !oobeLocallyDismissed;
  canUseSideHistoryNavRef.current = windowMode === 'main' && !showOobe;

  const isDebugInspectorEnabled =
    import.meta.env.DEV &&
    typeof window !== 'undefined' &&
    new URLSearchParams(window.location.search).get('debug') === '1';

  const visibleNavScreens = useMemo(
    () =>
      isDebugInspectorEnabled
        ? NAV_SCREENS
        : NAV_SCREENS.filter((entry) => !DEBUG_ONLY_SCREENS.has(entry.id)),
    [isDebugInspectorEnabled],
  );

  // Search filtering + keyword matching + category auto-expand
  const searchTokens = useMemo(
    () =>
      searchQuery
        .trim()
        .toLowerCase()
        .split(/\s+/)
        .filter(Boolean),
    [searchQuery],
  );
  const isSearching = searchTokens.length > 0;

  const filteredScreenMatches = useMemo(() => {
    const bypassFilter = !isSearching || activeScreen === 'screen-chat';
    return visibleNavScreens
      .map((entry) => {
        const title = resolveNavTitle(entry.titleKey, tr);
        const states = SCREEN_STATE_INVENTORY[entry.id] as readonly string[];
        if (bypassFilter) {
          return { entry, title, matched: true, matchedKeywords: [] as string[] };
        }
        const haystack = `${title} ${entry.id} ${entry.layer} ${entry.keywords.join(' ')} ${states.join(' ')}`.toLowerCase();
        const matched = searchTokens.every((tok) => haystack.includes(tok));
        const matchedKeywords = entry.keywords.filter((kw) =>
          searchTokens.some((tok) => kw.toLowerCase().includes(tok)),
        );
        return { entry, title, matched, matchedKeywords };
      })
      .filter((item) => item.matched);
  }, [visibleNavScreens, tr, isSearching, searchTokens, activeScreen]);

  const visibleNavIds = useMemo(
    () => filteredScreenMatches.map((m) => m.entry.id),
    [filteredScreenMatches],
  );

  const handleSidebarKeyDown = useCallback(
    (evt: KeyboardEvent<HTMLElement>) => {
      if (visibleNavIds.length === 0) return;
      if (evt.key !== 'ArrowDown' && evt.key !== 'ArrowUp') return;

      evt.preventDefault();
      const focusedId = (document.activeElement as HTMLElement | null)?.dataset.navScreen as
        | ScreenId
        | undefined;
      const currentIdx = focusedId
        ? visibleNavIds.indexOf(focusedId)
        : visibleNavIds.indexOf(activeScreen);
      const safeCurrent = currentIdx >= 0 ? currentIdx : 0;
      const nextIdx =
        evt.key === 'ArrowDown'
          ? (safeCurrent + 1) % visibleNavIds.length
          : (safeCurrent - 1 + visibleNavIds.length) % visibleNavIds.length;
      const nextId = visibleNavIds[nextIdx];
      if (nextId) {
        navButtonRefs.current[nextId]?.focus();
        navigateToScreen(nextId);
      }
    },
    [visibleNavIds, activeScreen, navigateToScreen],
  );

  // Locale & Theme Options + Circular Bubble Theme Reveal
  const localeOptions: readonly SidebarSelectOption<SupportedLocale>[] = useMemo(
    () =>
      SUPPORTED_LOCALES.map((code) => ({
        value: code,
        label: LOCALE_METADATA[code].nativeName,
        detail: code === 'fa' ? 'FA · RTL' : code.toUpperCase(),
        icon: <LocaleFlagIcon locale={code} data-testid={`locale-option-flag-${code}`} />,
      })),
    [],
  );

  const themeOptions: readonly SidebarSelectOption<ThemeMode>[] = useMemo(
    () => [
      { value: 'light', label: tr.t('controls.theme.light'), icon: <SunIcon size={14} /> },
      { value: 'dark', label: tr.t('controls.theme.dark'), icon: <MoonIcon size={14} /> },
      { value: 'system', label: tr.t('controls.theme.system') },
    ],
    [tr],
  );

  const [bubbleReveal, setBubbleReveal] = useState<{
    readonly key: number;
    readonly fromTheme: 'light' | 'dark';
    readonly targetTheme: 'light' | 'dark';
    readonly x: number;
    readonly y: number;
    readonly r: number;
  } | null>(null);
  const bubbleTimerRef = useRef<number | null>(null);
  const bubbleSeqRef = useRef(0);
  const themeRevealShellRef = useRef<HTMLDivElement | null>(null);
  const themeRevealAnimRef = useRef<Animation | null>(null);

  useEffect(() => {
    if (reducedMotion) {
      if (bubbleTimerRef.current !== null) {
        window.clearTimeout(bubbleTimerRef.current);
        bubbleTimerRef.current = null;
      }
      try {
        themeRevealAnimRef.current?.cancel();
      } catch {
        // ignore cancel errors
      }
      themeRevealAnimRef.current = null;
      setBubbleReveal(null);
    }
  }, [reducedMotion]);

  useLayoutEffect(() => {
    try {
      themeRevealAnimRef.current?.cancel();
    } catch {
      // ignore cancel errors
    }
    themeRevealAnimRef.current = null;

    if (!bubbleReveal || reducedMotion) return undefined;
    const shellEl = themeRevealShellRef.current;
    if (!shellEl || typeof shellEl.animate !== 'function') return undefined;

    try {
      const anim = shellEl.animate(
        [
          { clipPath: `circle(0px at ${bubbleReveal.x}px ${bubbleReveal.y}px)` },
          { clipPath: `circle(${Math.ceil(bubbleReveal.r)}px at ${bubbleReveal.x}px ${bubbleReveal.y}px)` },
        ],
        {
          duration: 600,
          easing: 'cubic-bezier(0.4, 0, 0.2, 1)',
          fill: 'both',
        },
      );
      themeRevealAnimRef.current = anim;
    } catch {
      // Fallback CSS animation on .is-theme-bubbling handles environments without WAAPI clipPath
    }

    return () => {
      try {
        themeRevealAnimRef.current?.cancel();
      } catch {
        // ignore cancel errors
      }
      themeRevealAnimRef.current = null;
    };
  }, [bubbleReveal, reducedMotion]);

  useEffect(() => {
    return () => {
      if (bubbleTimerRef.current !== null) {
        window.clearTimeout(bubbleTimerRef.current);
      }
      try {
        themeRevealAnimRef.current?.cancel();
      } catch {
        // ignore cancel errors
      }
      themeRevealAnimRef.current = null;
    };
  }, []);

  const handleThemeChangeWithBubble = useCallback(
    (nextTheme: ThemeMode, origin?: SelectRevealOrigin) => {
      const persistTheme = () => {
        void runAction((b) => b.setThemeMode(nextTheme)).catch((err: unknown) => {
          pushToast({
            id: `theme-err-${Date.now()}`,
            tone: 'warning',
            text: `${tr.t('controls.theme.label')}: ${err instanceof Error ? err.message : String(err)}`,
          });
        });
      };

      const targetResolved: 'light' | 'dark' =
        nextTheme === 'light'
          ? 'light'
          : nextTheme === 'dark'
            ? 'dark'
            : typeof window !== 'undefined' &&
                typeof window.matchMedia === 'function' &&
                window.matchMedia('(prefers-color-scheme: dark)').matches
              ? 'dark'
              : 'light';

      if (reducedMotion || targetResolved === resolvedTheme || typeof document === 'undefined') {
        if (bubbleTimerRef.current !== null) {
          window.clearTimeout(bubbleTimerRef.current);
          bubbleTimerRef.current = null;
        }
        setBubbleReveal(null);
        setThemeModeLocal(nextTheme);
        persistTheme();
        return;
      }

      const vw = typeof window !== 'undefined' ? window.innerWidth : 1280;
      const vh = typeof window !== 'undefined' ? window.innerHeight : 800;
      const x = origin && origin.x > 0 ? origin.x : vw / 2;
      const y = origin && origin.y > 0 ? origin.y : vh / 2;
      const maxRadius = Math.hypot(Math.max(x, vw - x), Math.max(y, vh - y));

      const rootEl = document.documentElement;
      rootEl.style.setProperty('--theme-reveal-x', `${x}px`);
      rootEl.style.setProperty('--theme-reveal-y', `${y}px`);
      rootEl.style.setProperty('--theme-reveal-r', `${maxRadius}px`);

      const docWithTransition = document as unknown as {
        startViewTransition?: (cb: () => void) =>
          | { ready?: Promise<void>; finished?: Promise<void> }
          | undefined;
      };

      if (!isTauriLinuxWebKit() && typeof docWithTransition.startViewTransition === 'function') {
        try {
          const transition = docWithTransition.startViewTransition(() => {
            rootEl.setAttribute('data-theme', nextTheme);
            rootEl.setAttribute('data-resolved-theme', targetResolved);
            flushSync(() => {
              setThemeModeLocal(nextTheme);
            });
            persistTheme();
          });
          void transition?.ready
            ?.then(() => {
              try {
                if (typeof rootEl.animate === 'function') {
                  rootEl.animate(
                    {
                      clipPath: [
                        `circle(0px at ${x}px ${y}px)`,
                        `circle(${maxRadius}px at ${x}px ${y}px)`,
                      ],
                    },
                    {
                      duration: 680,
                      easing: 'cubic-bezier(0.4, 0, 0.2, 1)',
                      fill: 'both',
                      pseudoElement: '::view-transition-new(root)',
                    },
                  );
                }
              } catch {
                // Ignore WAAPI pseudo-element errors cleanly
              }
            })
            .catch(() => undefined);
          void transition?.finished?.catch(() => undefined);
        } catch {
          setThemeModeLocal(nextTheme);
          persistTheme();
        }
        return;
      }

      if (bubbleTimerRef.current !== null) {
        window.clearTimeout(bubbleTimerRef.current);
      }
      bubbleSeqRef.current += 1;
      setBubbleReveal({
        key: bubbleSeqRef.current,
        fromTheme: resolvedTheme,
        targetTheme: targetResolved,
        x,
        y,
        r: maxRadius,
      });
      setThemeModeLocal(nextTheme);
      persistTheme();

      bubbleTimerRef.current = window.setTimeout(() => {
        setBubbleReveal(null);
        bubbleTimerRef.current = null;
      }, 640);
    },
    [reducedMotion, resolvedTheme, setThemeModeLocal, runAction, pushToast, tr],
  );

  const activeNavEntry = useMemo(
    () => NAV_SCREENS.find((n) => n.id === activeScreen) ?? NAV_SCREENS[0],
    [activeScreen],
  );

  const activeScreenStates = SCREEN_STATE_INVENTORY[activeScreen] as readonly AnyScreenStateId[];

  const pendingSecretsCount = snapshot.secrets.pendingRequests.length;
  const openIncidentsCount = snapshot.incidents.filter((i) => !i.resolved).length;

  const toastOverlay = (
    <>
      {toastStack.length > 0 && (
        <div className="sen-toast-stack" data-testid="global-toast-stack">
          {toastStack.map((toast) => (
            <ToastBanner
              key={toast.id}
              message={toast.text}
              tone={toast.tone}
              actionLabel={toast.actionLabel}
              onAction={toast.onAction}
              onDismiss={getStableToastDismiss(toast.id)}
            />
          ))}
        </div>
      )}

      <ConfirmDialog
        open={windowMode === 'main' && globalConfirm !== null && activeScreen !== 'screen-chat'}
        title={globalConfirm?.title ?? ''}
        toolLabel={globalConfirm?.toolLabel ?? ''}
        callerOrigin={globalConfirm?.callerOrigin}
        detailBody={globalConfirm?.detailBody ?? ''}
        telegramPreview={globalConfirm?.telegramPreview ?? null}
        allowRemember={globalConfirm?.allowRememberCheckbox ?? true}
        approveLabel={globalConfirm?.telegramPreview ? undefined : tr.t('modals.confirm.approveNoReturn')}
        declineLabel={tr.t('modals.confirm.declineEsc')}
        data-testid="global-confirm-dialog"
        onApprove={(remember) => {
          setGlobalConfirm(null);
          void runAction((b) => b.resolveConfirmation('desktop', 'approved', remember));
          pushToast({
            id: nextToastId('confirm-approved'),
            tone: 'success',
            text: tr.t('toast.settingApplied'),
          });
        }}
        onDecline={() => {
          setGlobalConfirm(null);
          void runAction((b) => b.resolveConfirmation('desktop', 'declined'));
          pushToast({
            id: nextToastId('confirm-declined'),
            tone: 'info',
            text: tr.t('toast.settingApplied'),
          });
        }}
      />
    </>
  );

  useEffect(() => {
    if (windowMode !== 'main' || !isTauriRuntime()) return undefined;
    let mounted = true;
    let unlisten: (() => void) | null = null;
    void import('@tauri-apps/api/event')
      .then(({ listen }) =>
        listen<{ readonly conversationId?: string }>('chat://open-conversation', (evt) => {
          if (!mounted) return;
          const convId =
            typeof evt.payload.conversationId === 'string'
              ? evt.payload.conversationId.trim()
              : '';
          if (convId) {
            setPendingChatConvId(convId);
          }
          setSidebarActivity(null);
          void runAction((b) => b.navigate('screen-chat')).catch(() => undefined);
          if (convId) {
            window.dispatchEvent(
              new CustomEvent('dictator-liberated:open-chat', { detail: { conversationId: convId } }),
            );
          }
        }),
      )
      .then((fn) => {
        if (mounted) {
          unlisten = fn;
        } else {
          fn();
        }
      })
      .catch(() => undefined);
    return () => {
      mounted = false;
      unlisten?.();
    };
  }, [runAction, windowMode]);

  useEffect(() => {
    if (windowMode === 'main' || windowMode === 'vm_detached' || !isTauriRuntime()) {
      return undefined;
    }
    let mounted = true;
    let unlisten: (() => void) | null = null;
    void import('@tauri-apps/api/event')
      .then(({ listen }) =>
        listen<unknown>('dictator-liberated://overlay-solid-runtime', (evt) => {
          if (!mounted || !evt.payload || typeof evt.payload !== 'object') return;
          const payload = evt.payload as { readonly solid?: unknown };
          if (payload.solid === true) {
            document.documentElement.dataset.overlaySolidRuntime = 'true';
          } else if (payload.solid === false) {
            delete document.documentElement.dataset.overlaySolidRuntime;
          }
        }),
      )
      .then((fn) => {
        if (mounted) {
          unlisten = fn;
        } else {
          fn();
        }
      })
      .catch(() => undefined);
    return () => {
      mounted = false;
      void Promise.resolve(unlisten?.()).catch(() => undefined);
    };
  }, [windowMode]);

  // Dedicated Multi-Window Modes
  if (windowMode === 'tray_popover') {
    return (
      <TrayPopoverWindowView
        resolvedTheme={resolvedTheme}
        reducedMotion={reducedMotion}
        isPageHidden={isPageHidden}
        direction={direction}
        locale={locale}
        onQuitRequested={() => {
          void bridge.quitApp?.().catch(() => undefined);
        }}
      />
    );
  }

  if (windowMode === 'dictation_hud') {
    const hudPhaseOverride = initialRoute.state as HudPhase | undefined;
    return <DictationHudWindowView initialPhaseOverride={hudPhaseOverride} />;
  }

  if (windowMode === 'permission_guide') {
    const target: PermissionTarget =
      permissionTargetOverride ?? initialRoute.permissionTarget ?? 'accessibility';
    const granted =
      target === 'microphone'
        ? snapshot.dictation.microphoneStatus === 'granted'
        : target === 'speech'
          ? snapshot.dictation.speechPermissionStatus === 'granted'
          : snapshot.dictation.accessibilityStatus === 'granted';
    return (
      <PermissionGuideWindowView
        resolvedTheme={resolvedTheme}
        reducedMotion={reducedMotion}
        direction={direction}
        locale={locale}
        target={target}
        granted={granted}
        onOpenOsSettings={(permTarget) => {
          void runAction((b) => b.grantPermission(permTarget));
        }}
      />
    );
  }

  if (windowMode === 'confirm_overlay') {
    return <ConfirmOverlayWindowView />;
  }

  if (windowMode === 'reply_toast') {
    return <ReplyToastWindowView />;
  }

  if (windowMode === 'vm_detached') {
    return (
      <>
        <DetachedVmWindowView />
        {toastOverlay}
      </>
    );
  }

  const bubbleOverlay = bubbleReveal ? (
    <>
      <div
        key={bubbleReveal.key}
        className="sen-theme-bubble-overlay"
        data-testid="theme-bubble-reveal"
        data-target-theme={bubbleReveal.targetTheme}
        aria-hidden="true"
        style={
          {
            '--bubble-x': `${bubbleReveal.x}px`,
            '--bubble-y': `${bubbleReveal.y}px`,
            '--bubble-size': `${bubbleReveal.r * 2}px`,
            '--bubble-bg': bubbleReveal.targetTheme === 'dark' ? '#0f0f0f' : '#f7f7f7',
            '--bubble-from-bg': bubbleReveal.fromTheme === 'dark' ? '#0f0f0f' : '#f7f7f7',
          } as CSSProperties
        }
      />
      <div
        key={`ring-${bubbleReveal.key}`}
        className="sen-theme-bubble-ring"
        aria-hidden="true"
        style={
          {
            '--bubble-x': `${bubbleReveal.x}px`,
            '--bubble-y': `${bubbleReveal.y}px`,
            '--bubble-size': `${bubbleReveal.r * 2}px`,
            '--bubble-ring-color':
              bubbleReveal.targetTheme === 'dark'
                ? 'rgba(139, 92, 246, 0.36)'
                : 'rgba(59, 130, 246, 0.32)',
          } as CSSProperties
        }
      />
    </>
  ) : null;

  const vmStatusLabel = formatVmPhaseLabel(snapshot.vm.phase, tr);
  const isChatScreen = activeScreen === 'screen-chat';

  const mainContent = showOobe ? (
    <>
      {bubbleOverlay}
      <div
        ref={themeRevealShellRef}
        className={[
          'sen-theme-reveal-surface',
          bubbleReveal ? 'is-theme-bubbling' : '',
        ]
          .filter(Boolean)
          .join(' ')}
      >
        <Suspense fallback={null}>
          <OobeFlow
            onThemeChange={(mode, origin) => {
              handleThemeChangeWithBubble(mode, origin);
            }}
            onDismissOobe={() => {
              setOobeLocallyDismissed(true);
            }}
            workspaceSetupActive={workspaceSetup.active}
            workspaceSetupPaused={isWorkspaceSetupPaused}
            workspaceSetupWhisper={workspaceSetup.installWhisper}
            workspaceSetupError={workspaceSetup.error}
            onStartWorkspaceSetup={(installWhisper) => {
              void handleStartWorkspaceSetup(installWhisper);
            }}
            onPauseWorkspaceSetup={() => {
              void handlePauseWorkspaceSetup();
            }}
            onResumeWorkspaceSetup={() => {
              void handleResumeWorkspaceSetup();
            }}
          />
        </Suspense>
      </div>
      {toastOverlay}
    </>
  ) : (
    <>
      {bubbleOverlay}
      <div
        ref={themeRevealShellRef}
        className={[
          'sen-app-shell',
          isChatScreen ? 'sen-app-shell--chat' : '',
          bubbleReveal ? 'is-theme-bubbling' : '',
        ]
          .filter(Boolean)
          .join(' ')}
        data-window-mode="main"
        data-testid="desktop-shell"
        data-active-screen={activeScreen}
        data-active-layer={activeNavEntry?.layer ?? 'Screen_MainSettingsHome'}
        data-active-state={activeState}
        data-resolved-theme={resolvedTheme}
        data-reduced-motion={reducedMotion ? 'true' : 'false'}
        data-timers-paused={isPageHidden ? 'true' : 'false'}
        dir={direction}
        lang={locale}
      >
      {mobileSidebarOpen ? (
        <div
          className="sen-sidebar-backdrop"
          data-testid="mobile-sidebar-backdrop"
          aria-hidden="true"
          onClick={() => {
            setMobileSidebarOpen(false);
          }}
        />
      ) : null}

      {/* Searchable Left Navigation Sidebar */}
      <aside
        className={[
          'sen-sidebar',
          isChatScreen ? 'is-icon-rail' : '',
          mobileSidebarOpen ? 'is-open' : '',
        ]
          .filter(Boolean)
          .join(' ')}
        data-sidebar-mode={isChatScreen ? 'icon' : 'full'}
        aria-label="Settings navigation"
        data-testid="app-sidebar"
      >
        <div className="sen-sidebar-search-wrap" hidden={isChatScreen}>
          <span className="sen-sidebar-search-icon" aria-hidden="true">
            <SearchIcon size={14} />
          </span>
          <input
            type="search"
            className="sen-sidebar-search-input"
            aria-label={tr.t('nav.searchAriaLabel')}
            placeholder={tr.t('nav.searchPlaceholder')}
            data-testid="sidebar-search-input"
            disabled={isChatScreen}
            value={searchQuery}
            onChange={(e) => {
              setSearchQuery(e.target.value);
            }}
            onKeyDown={handleSidebarKeyDown}
          />
          {searchQuery ? (
            <button
              type="button"
              className="sen-sidebar-search-clear"
              aria-label={tr.t('common.clear')}
              data-testid="sidebar-search-clear"
              onClick={() => {
                setSearchQuery('');
              }}
            >
              <CloseXIcon size={12} />
            </button>
          ) : null}
        </div>

        <nav
          className="sen-sidebar-nav"
          aria-label="Screens"
          data-testid="sidebar-nav-list"
          onKeyDown={handleSidebarKeyDown}
        >
          {filteredScreenMatches.length === 0 ? (
            <div className="sen-sidebar-empty" data-testid="sidebar-search-empty">
              {tr.t('common.noResults')}
            </div>
          ) : (
            NAV_GROUPS.map((group) => {
              const items = filteredScreenMatches.filter((m) => m.entry.group === group.id);
              if (items.length === 0) return null;

              // Auto-expand categories while searching or in icon-rail mode
              const isCollapsed = !isChatScreen && !isSearching && Boolean(collapsedGroups[group.id]);

              return (
                <div key={group.id} className="sen-nav-group" data-nav-group={group.id}>
                  <button
                    type="button"
                    className="sen-nav-group-btn"
                    aria-expanded={!isCollapsed}
                    data-testid={`nav-group-toggle-${group.id}`}
                    onClick={() => {
                      setCollapsedGroups((prev) => ({
                        ...prev,
                        [group.id]: !prev[group.id],
                      }));
                    }}
                  >
                    <span>{tr.t(group.labelKey)}</span>
                    <span
                      className={['sen-nav-group-chevron', isCollapsed ? 'is-collapsed' : '']
                        .filter(Boolean)
                        .join(' ')}
                    >
                      <ChevronDownIcon size={13} />
                    </span>
                  </button>

                  {!isCollapsed && (
                    <div className="sen-nav-list">
                      {items.map(({ entry, title, matchedKeywords }) => {
                        const isActive = activeScreen === entry.id;
                        const showAttentionBadge =
                          (entry.id === 'screen-secrets' && pendingSecretsCount > 0) ||
                          (entry.id === 'screen-home' &&
                            (openIncidentsCount > 0 || snapshot.attentionAlert !== null));

                        return (
                          <button
                            key={entry.id}
                            ref={(el) => {
                              navButtonRefs.current[entry.id] = el;
                            }}
                            type="button"
                            title={title}
                            aria-label={title}
                            data-nav-screen={entry.id}
                            data-testid={`nav-item-${entry.id}`}
                            aria-current={isActive ? 'page' : undefined}
                            className={['sen-nav-item', isActive ? 'is-active' : '']
                              .filter(Boolean)
                              .join(' ')}
                            onClick={() => {
                              navigateToScreen(entry.id);
                            }}
                          >
                            <span className="sen-nav-item-main">
                              <span className="sen-nav-item-left">
                                <span className="sen-nav-item-icon">{entry.renderIcon()}</span>
                                <span className="sen-nav-item-label">
                                  {renderHighlightedText(title, searchTokens)}
                                </span>
                              </span>
                              <span className="sen-nav-item-badges">
                                {showAttentionBadge ? (
                                  <span
                                    className="sen-nav-badge-dot sen-nav-badge-dot--warning"
                                    title="Attention needed"
                                    data-testid={`nav-badge-attention-${entry.id}`}
                                  />
                                ) : null}
                              </span>
                            </span>

                            {matchedKeywords.length > 0 && (
                              <span className="sen-nav-item-submatches">
                                {matchedKeywords.slice(0, 3).map((kw) => (
                                  <span key={kw} className="sen-nav-submatch-chip">
                                    {renderHighlightedText(kw, searchTokens)}
                                  </span>
                                ))}
                              </span>
                            )}
                          </button>
                        );
                      })}
                    </div>
                  )}
                </div>
              );
            })
          )}
        </nav>

        {/* Sidebar Nav Preferences (Language above Appearance) */}
        <div className="sen-sidebar-prefs" data-testid="sidebar-nav-controls">
          <SidebarSelectRow<SupportedLocale>
            icon={<GlobeIcon size={15} />}
            label={tr.t('controls.locale.label')}
            ariaLabel={tr.t('controls.locale.label')}
            value={locale}
            valueAccessory={<LocaleFlagIcon locale={locale} data-testid={`locale-flag-${locale}`} />}
            options={localeOptions}
            data-testid="sidebar-locale-select"
            onChange={(nextLocale) => {
              setLocaleLocal(nextLocale);
              void runAction((b) => b.setLocale(nextLocale));
              pushToast({
                id: nextToastId('locale-changed'),
                tone: 'success',
                text: createTranslator(nextLocale).t('toast.languageChanged'),
              });
            }}
          />

          <SidebarSelectRow<ThemeMode>
            icon={resolvedTheme === 'dark' ? <MoonIcon size={15} /> : <SunIcon size={15} />}
            label={tr.t('controls.theme.label')}
            ariaLabel={tr.t('controls.theme.label')}
            value={themeMode}
            options={themeOptions}
            data-testid="sidebar-theme-select"
            onChange={(nextTheme, origin) => {
              handleThemeChangeWithBubble(nextTheme, origin);
            }}
          />
        </div>

        {/* Sidebar Live Status Footer */}
        <SidebarStatusFooter
          isChatScreen={isChatScreen}
          isWorkspaceSetupInProgress={isWorkspaceSetupInProgress}
          vmPhase={snapshot.vm.phase}
          vmStatusLabel={vmStatusLabel}
          sidebarActivity={sidebarActivity}
          onClearActivity={() => {
            setSidebarActivity(null);
          }}
          onOpenChatActivity={(targetId) => {
            setSidebarActivity(null);
            setPendingChatConvId(targetId);
            navigateToScreen('screen-chat');
            window.dispatchEvent(
              new CustomEvent('dictator-liberated:open-chat', {
                detail: { conversationId: targetId },
              }),
            );
          }}
          onNavigateHome={() => {
            navigateToScreen('screen-home');
          }}
        />
      </aside>

      {/* Main Content Pane + Sticky Adaptive Top Bar */}
      <div className={['sen-main-pane', isChatScreen ? 'sen-main-pane--chat' : ''].filter(Boolean).join(' ')}>
        <header
          ref={topbarRef}
          className="sen-topbar"
          data-testid="app-topbar"
          data-scrolled="false"
        >
          <div className="sen-topbar-primary">
            <div className="sen-topbar-left">
              <button
                type="button"
                className="sen-mobile-menu-btn"
                aria-label="Toggle navigation menu"
                aria-expanded={mobileSidebarOpen}
                data-testid="mobile-sidebar-toggle"
                onClick={() => {
                  setMobileSidebarOpen((open) => !open);
                }}
              >
                <MenuIcon size={16} />
              </button>

              <div className="sen-history-controls">
                <button
                  type="button"
                  className="sen-history-btn"
                  aria-label={tr.t('nav.backTooltip')}
                  title={tr.t('nav.backTooltip')}
                  data-testid="nav-back-btn"
                  disabled={!canGoBack}
                  onClick={handleGoBack}
                >
                  <ChevronLeftIcon size={15} />
                </button>
                <button
                  type="button"
                  className="sen-history-btn"
                  aria-label="Forward to next screen"
                  title="Forward to next screen"
                  data-testid="nav-forward-btn"
                  disabled={!canGoForward}
                  onClick={handleGoForward}
                >
                  <ChevronRightIcon size={15} />
                </button>
              </div>

              <div className="sen-topbar-title-group">
                <h1 className="sen-topbar-title" data-testid="topbar-screen-title">
                  {activeNavEntry ? resolveNavTitle(activeNavEntry.titleKey, tr) : tr.t('app.title')}
                </h1>
              </div>
            </div>

            <div className="sen-topbar-controls">
              {isDebugInspectorEnabled ? (
                <button
                  type="button"
                  className={['sen-inspector-toggle', inspectorOpen ? 'is-open' : '']
                    .filter(Boolean)
                    .join(' ')}
                  aria-expanded={inspectorOpen}
                  aria-controls="sen-state-inspector-drawer"
                  data-testid="state-inspector-toggle"
                  onClick={() => {
                    setInspectorOpen((prev) => !prev);
                  }}
                >
                  <span>States</span>
                  <ChevronDownIcon size={12} />
                </button>
              ) : null}
            </div>
          </div>

          {isDebugInspectorEnabled && inspectorOpen && (
            <div
              id="sen-state-inspector-drawer"
              className="sen-inspector-drawer"
              data-testid="state-inspector-drawer"
            >
              <div className="sen-inspector-meta">
                <Badge mono data-testid="topbar-layer-badge">
                  <bdi dir="ltr">{activeNavEntry?.layer ?? 'Screen_MainSettingsHome'}</bdi>
                </Badge>
                <Badge mono data-testid="topbar-state-badge">
                  <bdi dir="ltr">{activeState}</bdi>
                </Badge>
              </div>
              <div
                className="sen-topbar-state-strip"
                role="group"
                aria-label="Active screen state switcher"
                data-testid="topbar-state-strip"
              >
                {activeScreenStates.map((st) => {
                  const selected = st === activeState;
                  return (
                    <button
                      key={st}
                      type="button"
                      aria-pressed={selected}
                      data-topbar-state={st}
                      data-testid={`topbar-state-pill-${st}`}
                      className={['sen-topbar-state-pill', selected ? 'is-active' : '']
                        .filter(Boolean)
                        .join(' ')}
                      onClick={() => {
                        void runAction((b) => b.setScreenState(activeScreen, st));
                      }}
                    >
                      {st}
                    </button>
                  );
                })}
              </div>
            </div>
          )}
        </header>

        <main
          className={['sen-screen-viewport', isChatScreen ? 'sen-screen-viewport--chat' : '']
            .filter(Boolean)
            .join(' ')}
          data-layer={activeNavEntry?.layer ?? 'Screen_MainSettingsHome'}
          data-state={activeState}
          data-testid="screen-viewport"
        >
          <Suspense fallback={null}>
            {renderActiveScreen(activeScreen, {
              pendingConfirmation: globalConfirm,
              onApproveConfirmation: (remember) => {
                setGlobalConfirm(null);
                void runAction((b) => b.resolveConfirmation('desktop', 'approved', remember));
              },
              onDeclineConfirmation: () => {
                setGlobalConfirm(null);
                void runAction((b) => b.resolveConfirmation('desktop', 'declined'));
              },
              pendingOpenConversationId: pendingChatConvId,
              onConsumePendingConversation: () => {
                setPendingChatConvId(null);
              },
            })}
          </Suspense>
        </main>
      </div>

      <WorkspaceSetupPill
        active={workspaceSetup.active}
        paused={isWorkspaceSetupPaused}
        locale={locale}
        installWhisper={workspaceSetup.installWhisper}
        error={workspaceSetup.error ?? workspaceLastError}
        failedAddon={primaryFailedAddon}
        completedAt={workspaceSetup.completedAt}
        dismissed={workspaceSetup.dismissed}
        vmPhase={snapshot.vm.phase}
        provisioning={snapshot.provisioning}
        activeInstall={snapshot.plugins.activeInstall}
        whisperInstalled={whisperInstalled}
        desktopInstalled={desktopStrictlyInstalled}
        consoleLines={snapshot.vm.consoleLines}
        bootStageLabel={snapshot.vm.bootStageLabel ?? null}
        bootProgressPercent={snapshot.vm.bootProgressPercent ?? null}
        onOpenComputer={() => {
          navigateToScreen('screen-computer');
        }}
        onPause={() => {
          void handlePauseWorkspaceSetup();
        }}
        onResume={() => {
          void handleResumeWorkspaceSetup();
        }}
        onRetry={() => {
          void handleStartWorkspaceSetup(workspaceSetup.installWhisper);
        }}
        onRetryAddon={(addonId) => {
          setWorkspaceSetup((prev) => ({
            ...prev,
            error: null,
            dismissed: false,
          }));
          void runAction((b) => b.retryFailedPlugin(addonId)).catch((err: unknown) => {
            const msg = err instanceof Error ? err.message : String(err);
            pushToast({
              id: `retry-addon-err-${Date.now()}`,
              text: msg,
              tone: 'error',
            });
          });
        }}
        onDismiss={() => {
          setWorkspaceSetup((prev) => ({
            ...prev,
            active: false,
            paused: false,
            pausedStage: null,
            error: null,
            completedAt: null,
            dismissed: true,
          }));
        }}
      />

      {toastOverlay}
      </div>
    </>
  );

  return (
    <>
      {mainContent}
      <ProviderAuthCelebration />
      <Suspense fallback={null}>
        <TelegramLinkCelebration />
      </Suspense>
    </>
  );
}

/* ============================================================================
 * 6. Root App Wrapper (Provides Theme -> Motion -> I18n -> Bridge)
 * ============================================================================ */

export interface AppProps {
  readonly initialLocale?: SupportedLocale;
  readonly defaultTheme?: ThemeMode;
  readonly reducedMotionOverride?: boolean | null;
  readonly windowMode?: DesktopWindowMode;
  readonly initialScreen?: ScreenId;
  readonly initialState?: AnyScreenStateId;
  readonly permissionTarget?: PermissionTarget;
  readonly bridge?: DictatorLiberatedBridge;
  readonly initialSnapshot?: AppSnapshot;
}

export function App({
  initialLocale,
  defaultTheme = 'system',
  reducedMotionOverride,
  windowMode,
  initialScreen,
  initialState,
  permissionTarget,
  bridge,
  initialSnapshot,
}: AppProps) {
  const route = useMemo(() => parseLocationRoute(), []);
  const effectiveLocale = initialLocale ?? initialSnapshot?.locale ?? route.locale ?? 'en';

  return (
    <ThemeProvider defaultMode={defaultTheme}>
      <MotionProvider reducedMotionOverride={reducedMotionOverride}>
        <I18nProvider defaultLocale={effectiveLocale}>
          <BridgeProvider bridge={bridge} initialSnapshot={initialSnapshot}>
            <AppShell
              windowModeOverride={windowMode}
              initialScreenOverride={initialScreen}
              initialStateOverride={initialState}
              permissionTargetOverride={permissionTarget}
            />
          </BridgeProvider>
        </I18nProvider>
      </MotionProvider>
    </ThemeProvider>
  );
}

export default App;
