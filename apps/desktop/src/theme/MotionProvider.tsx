import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useState,
  type ReactNode,
} from 'react';
import {
  resolveMotionConfig,
  springHud,
  springPanel,
  springSnappy,
  type ResolvedMotionTransition,
  type SpringConfig,
} from '@dictator-liberated/design-tokens';

export type MotionPreference = 'system' | 'reduce' | 'standard';

export interface MotionContextValue {
  readonly reducedMotion: boolean;
  readonly systemReducedMotion: boolean;
  readonly preference: MotionPreference;
  readonly snappy: ResolvedMotionTransition;
  readonly panel: ResolvedMotionTransition;
  readonly hud: ResolvedMotionTransition;
  setPreference: (preference: MotionPreference) => void;
  setReducedMotionOverride: (override: boolean | null) => void;
  resolveTransition: (preset: SpringConfig) => ResolvedMotionTransition;
}

const MotionContext = createContext<MotionContextValue | null>(null);

const REDUCED_MOTION_QUERY = '(prefers-reduced-motion: reduce)';

function readSystemReducedMotion(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') {
    return false;
  }
  return window.matchMedia(REDUCED_MOTION_QUERY).matches;
}

export interface MotionProviderProps {
  readonly children: ReactNode;
  readonly defaultPreference?: MotionPreference;
  readonly reducedMotionOverride?: boolean | null;
  readonly onReducedMotionChange?: (reduced: boolean) => void;
}

export function MotionProvider({
  children,
  defaultPreference = 'system',
  reducedMotionOverride: controlledOverride,
  onReducedMotionChange,
}: MotionProviderProps) {
  const [preference, setPreferenceState] = useState<MotionPreference>(defaultPreference);
  const [internalOverride, setInternalOverride] = useState<boolean | null>(null);
  const [systemReducedMotion, setSystemReducedMotion] = useState<boolean>(readSystemReducedMotion);

  const effectiveOverride =
    controlledOverride !== undefined ? controlledOverride : internalOverride;

  useEffect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') {
      return;
    }

    const mediaQuery = window.matchMedia(REDUCED_MOTION_QUERY);
    const update = (matches: boolean) => {
      setSystemReducedMotion(matches);
    };

    update(mediaQuery.matches);

    const onChange = (event: MediaQueryListEvent) => {
      update(event.matches);
    };

    if (typeof mediaQuery.addEventListener === 'function') {
      mediaQuery.addEventListener('change', onChange);
      return () => {
        mediaQuery.removeEventListener('change', onChange);
      };
    }

    return undefined;
  }, []);

  const setPreference = useCallback((nextPreference: MotionPreference) => {
    setInternalOverride(null);
    setPreferenceState(nextPreference);
  }, []);

  const setReducedMotionOverride = useCallback((override: boolean | null) => {
    setInternalOverride(override);
    if (override === null) {
      setPreferenceState('system');
    } else {
      setPreferenceState(override ? 'reduce' : 'standard');
    }
  }, []);

  const reducedMotion =
    effectiveOverride !== null
      ? effectiveOverride
      : preference === 'reduce'
        ? true
        : preference === 'standard'
          ? false
          : systemReducedMotion;

  useLayoutEffect(() => {
    if (typeof document !== 'undefined') {
      document.documentElement.setAttribute(
        'data-reduced-motion',
        reducedMotion ? 'true' : 'false',
      );
    }
    onReducedMotionChange?.(reducedMotion);
  }, [reducedMotion, onReducedMotionChange]);

  const resolveTransition = useCallback(
    (preset: SpringConfig) => resolveMotionConfig(preset, reducedMotion),
    [reducedMotion],
  );

  const value = useMemo<MotionContextValue>(
    () => ({
      reducedMotion,
      systemReducedMotion,
      preference,
      snappy: resolveMotionConfig(springSnappy, reducedMotion),
      panel: resolveMotionConfig(springPanel, reducedMotion),
      hud: resolveMotionConfig(springHud, reducedMotion),
      setPreference,
      setReducedMotionOverride,
      resolveTransition,
    }),
    [
      reducedMotion,
      systemReducedMotion,
      preference,
      setPreference,
      setReducedMotionOverride,
      resolveTransition,
    ],
  );

  return <MotionContext.Provider value={value}>{children}</MotionContext.Provider>;
}

export function useMotion(): MotionContextValue {
  const ctx = useContext(MotionContext);
  if (!ctx) {
    throw new Error('useMotion must be used within a MotionProvider');
  }
  return ctx;
}
