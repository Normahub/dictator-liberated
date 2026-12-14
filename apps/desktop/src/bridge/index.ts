import { createTranslator, type SupportedLocale } from '@dictator-liberated/i18n';
import {
  createContext,
  createElement,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from 'react';
import { createBridge } from './tauriBridge';
import type {
  AppSnapshot,
  BridgeEventMap,
  BridgeEventName,
  DictatorLiberatedBridge,
  ToastMessage,
} from './types';

export * from './types';
export {
  createMockBridge,
  createInitialSnapshot,
  createMockPreviewSnapshot,
} from './mockBridge';
export { createBridge, isTauriRuntime, normalizeTauriSnapshot } from './tauriBridge';

function deepEqual(a: unknown, b: unknown): boolean {
  if (Object.is(a, b)) return true;
  if (a === null || b === null || typeof a !== 'object' || typeof b !== 'object') {
    return false;
  }
  if (Array.isArray(a)) {
    if (!Array.isArray(b) || a.length !== b.length) return false;
    for (let i = 0; i < a.length; i += 1) {
      if (!deepEqual(a[i], b[i])) return false;
    }
    return true;
  }
  if (Array.isArray(b)) return false;

  const recA = a as Record<string, unknown>;
  const recB = b as Record<string, unknown>;
  const keysA = Object.keys(recA);
  const keysB = Object.keys(recB);
  if (keysA.length !== keysB.length) return false;
  for (let i = 0; i < keysA.length; i += 1) {
    const key = keysA[i];
    if (key === undefined || !Object.prototype.hasOwnProperty.call(recB, key)) return false;
    if (!deepEqual(recA[key], recB[key])) return false;
  }
  return true;
}

function snapshotsEqual(prev: AppSnapshot | null, next: AppSnapshot): boolean {
  if (prev === next) return true;
  if (!prev) return false;
  if (
    prev.locale !== next.locale ||
    prev.themeMode !== next.themeMode ||
    prev.motionPreference !== next.motionPreference ||
    prev.reducedMotion !== next.reducedMotion ||
    prev.activeScreen !== next.activeScreen ||
    prev.trayVisualState !== next.trayVisualState ||
    prev.vm.phase !== next.vm.phase ||
    prev.vm.uptimeSeconds !== next.vm.uptimeSeconds ||
    prev.unsavedApiKeyDraft !== next.unsavedApiKeyDraft ||
    prev.lastDiagnosticsExportPath !== next.lastDiagnosticsExportPath
  ) {
    return false;
  }
  return deepEqual(prev, next);
}

function detectInitialLocale(): SupportedLocale {
  if (typeof navigator === 'undefined') {
    return 'en';
  }
  const lang = navigator.language.toLowerCase();
  if (lang.startsWith('ru')) return 'ru';
  if (lang.startsWith('uk')) return 'uk';
  if (lang.startsWith('es')) return 'es';
  if (lang.startsWith('it')) return 'it';
  if (lang.startsWith('fa')) return 'fa';
  return 'en';
}

export interface BridgeContextValue {
  readonly bridge: DictatorLiberatedBridge;
  readonly snapshot: AppSnapshot;
  readonly ready: boolean;
  readonly activeToast: ToastMessage | null;
  dismissToast: () => void;
  pushToast: (toast: ToastMessage) => void;
  runAction: (fn: (bridge: DictatorLiberatedBridge) => Promise<AppSnapshot>) => Promise<AppSnapshot>;
}

const BridgeContext = createContext<BridgeContextValue | null>(null);

export interface BridgeProviderProps {
  readonly children: ReactNode;
  readonly bridge?: DictatorLiberatedBridge;
  readonly initialSnapshot?: AppSnapshot;
}

export function BridgeProvider({
  children,
  bridge: providedBridge,
  initialSnapshot,
}: BridgeProviderProps) {
  const bridge = useMemo(
    () => providedBridge ?? createBridge(),
    [providedBridge],
  );

  const [snapshot, setSnapshot] = useState<AppSnapshot | null>(
    () => initialSnapshot ?? null,
  );
  const snapshotRef = useRef<AppSnapshot | null>(initialSnapshot ?? null);
  const [ready, setReady] = useState<boolean>(Boolean(initialSnapshot));
  const [loadError, setLoadError] = useState<string | null>(null);
  const [retryToken, setRetryToken] = useState<number>(0);
  const [activeToast, setActiveToast] = useState<ToastMessage | null>(null);
  const snapshotEpochRef = useRef<number>(0);
  const t = useMemo(() => createTranslator(detectInitialLocale()), []);

  const commitSnapshot = useCallback((next: AppSnapshot) => {
    if (snapshotsEqual(snapshotRef.current, next)) {
      return;
    }
    snapshotEpochRef.current += 1;
    snapshotRef.current = next;
    setSnapshot(next);
    setReady(true);
    setLoadError(null);
  }, []);

  useEffect(() => {
    let cancelled = false;
    const initialEpoch = snapshotEpochRef.current;
    setLoadError(null);
    void bridge
      .getSnapshot()
      .then((snap) => {
        if (!cancelled && snapshotEpochRef.current === initialEpoch) {
          commitSnapshot(snap);
        }
      })
      .catch((err: unknown) => {
        if (!cancelled && snapshotEpochRef.current === initialEpoch) {
          const detail = err instanceof Error ? err.message : String(err);
          setLoadError(detail || 'Backend connection error');
        }
      });

    const unsubSnapshot = bridge.subscribe('app://snapshot-updated', (next) => {
      if (!cancelled) {
        commitSnapshot(next);
      }
    });

    const unsubProvisioning = bridge.subscribe('vm://provisioning-progress', (prov) => {
      if (!cancelled && snapshotRef.current) {
        commitSnapshot({
          ...snapshotRef.current,
          provisioning: prov,
        });
      }
    });

    const unsubBootProgress = bridge.subscribe('vm://boot-progress', (boot) => {
      if (!cancelled && snapshotRef.current) {
        const currentPhase = snapshotRef.current.vm.phase;
        const nextPhase =
          boot.percent < 100 &&
          (currentPhase === 'Stopped' ||
            currentPhase === 'Failed' ||
            currentPhase === 'NotProvisioned')
            ? 'Starting'
            : currentPhase;
        const nextLabel = boot.label || snapshotRef.current.vm.bootStageLabel;
        if (
          nextPhase === currentPhase &&
          nextLabel === snapshotRef.current.vm.bootStageLabel &&
          boot.percent === snapshotRef.current.vm.bootProgressPercent
        ) {
          return;
        }
        commitSnapshot({
          ...snapshotRef.current,
          vm: {
            ...snapshotRef.current.vm,
            phase: nextPhase,
            bootStageLabel: nextLabel,
            bootProgressPercent: boot.percent,
          },
        });
      }
    });

    const pendingConsoleLines: string[] = [];
    let consoleFlushTimer: number | null = null;
    const flushConsoleLines = () => {
      consoleFlushTimer = null;
      if (cancelled || !snapshotRef.current || pendingConsoleLines.length === 0) {
        pendingConsoleLines.length = 0;
        return;
      }
      const batch = pendingConsoleLines.splice(0, pendingConsoleLines.length);
      const prevLines = snapshotRef.current.vm.consoleLines;
      const merged = [...prevLines];
      for (const line of batch) {
        if (merged[merged.length - 1] !== line) {
          merged.push(line);
        }
      }
      if (merged.length === prevLines.length) {
        return;
      }
      commitSnapshot({
        ...snapshotRef.current,
        vm: {
          ...snapshotRef.current.vm,
          consoleLines: merged.slice(-200),
        },
      });
    };

    const unsubConsoleLine = bridge.subscribe('vm://console-line', ({ line }) => {
      if (!cancelled && snapshotRef.current && line) {
        if (pendingConsoleLines[pendingConsoleLines.length - 1] !== line) {
          pendingConsoleLines.push(line);
          if (pendingConsoleLines.length > 200) {
            pendingConsoleLines.splice(0, pendingConsoleLines.length - 200);
          }
        }
        if (consoleFlushTimer === null) {
          consoleFlushTimer = window.setTimeout(flushConsoleLines, 200);
        }
      }
    });

    const unsubPluginProgress = bridge.subscribe('plugin://install-progress', (prog) => {
      if (!cancelled && snapshotRef.current) {
        const prevLines = snapshotRef.current.vm.consoleLines;
        const recentSet = new Set(prevLines.slice(-16));
        const extraLogs = prog.logLines.filter(
          (l) => l.trim().length > 0 && !recentSet.has(l),
        );
        const lowerStage = prog.stageName.toLowerCase();
        const isTerminal =
          lowerStage === 'done' ||
          lowerStage === 'failed' ||
          lowerStage === 'cancelled' ||
          (prog.progressPercent >= 100 && prog.stageIndex >= 14);
        commitSnapshot({
          ...snapshotRef.current,
          vm:
            extraLogs.length > 0
              ? {
                  ...snapshotRef.current.vm,
                  consoleLines: [...prevLines, ...extraLogs].slice(-200),
                }
              : snapshotRef.current.vm,
          plugins: {
            ...snapshotRef.current.plugins,
            activeInstall: isTerminal ? null : prog,
          },
        });
        if (lowerStage === 'failed') {
          const lastLog = prog.logLines[prog.logLines.length - 1]?.trim();
          setActiveToast({
            id: `plugin-fail-${prog.addonId}-${Date.now()}`,
            text: lastLog || `Failed to install ${prog.addonName}`,
            tone: 'error',
          });
        }
      }
    });

    const unsubToast = bridge.subscribe('ui://toast', (toast) => {
      if (!cancelled) {
        setActiveToast(toast);
      }
    });

    return () => {
      cancelled = true;
      if (consoleFlushTimer !== null) {
        window.clearTimeout(consoleFlushTimer);
        consoleFlushTimer = null;
      }
      pendingConsoleLines.length = 0;
      unsubSnapshot();
      unsubProvisioning();
      unsubBootProgress();
      unsubConsoleLine();
      unsubPluginProgress();
      unsubToast();
    };
  }, [bridge, retryToken, commitSnapshot]);

  const dismissToast = useCallback(() => {
    setActiveToast(null);
  }, []);

  const pushToast = useCallback((toast: ToastMessage) => {
    setActiveToast(toast);
  }, []);

  const runAction = useCallback(
    async (fn: (b: DictatorLiberatedBridge) => Promise<AppSnapshot>) => {
      const next = await fn(bridge);
      commitSnapshot(next);
      return next;
    },
    [bridge, commitSnapshot],
  );

  const value = useMemo<BridgeContextValue | null>(
    () =>
      snapshot === null
        ? null
        : {
            bridge,
            snapshot,
            ready,
            activeToast,
            dismissToast,
            pushToast,
            runAction,
          },
    [bridge, snapshot, ready, activeToast, dismissToast, pushToast, runAction],
  );

  const isOverlayWindow =
    typeof document !== 'undefined' && document.documentElement.dataset.overlayWindow === 'true';

  useEffect(() => {
    if (!isOverlayWindow || loadError === null) {
      return undefined;
    }
    const timer = window.setTimeout(() => {
      setRetryToken((n) => n + 1);
    }, 800);
    return () => {
      window.clearTimeout(timer);
    };
  }, [isOverlayWindow, loadError]);

  if (value === null) {
    if (isOverlayWindow) {
      return null;
    }
    return createElement(
      'div',
      {
        className: 'sen-bridge-boot',
        role: 'status',
        'aria-live': 'polite',
        style: {
          minHeight: '100vh',
          display: 'grid',
          placeItems: 'center',
          padding: '24px',
          background: 'var(--surface-canvas, #f4f4f6)',
          color: 'var(--text-primary, #111827)',
        },
      },
      createElement(
        'div',
        {
          style: {
            maxWidth: '420px',
            width: '100%',
            padding: '24px',
            borderRadius: '16px',
            background: 'var(--surface-card, #ffffff)',
            border: '1px solid var(--border-subtle, rgba(17, 24, 39, 0.1))',
            display: 'grid',
            gap: '12px',
            textAlign: 'center',
          },
        },
        loadError
          ? [
              createElement(
                'strong',
                { key: 'err-title', style: { fontSize: '16px' } },
                t.t('bridge.errorTitle'),
              ),
              createElement(
                'p',
                {
                  key: 'err-raw',
                  style: {
                    margin: 0,
                    fontSize: '12px',
                    color: 'var(--text-muted, #9ca3af)',
                    wordBreak: 'break-word',
                  },
                },
                loadError,
              ),
              createElement(
                'button',
                {
                  key: 'retry',
                  type: 'button',
                  onClick: () => {
                    setRetryToken((n) => n + 1);
                  },
                  style: {
                    marginTop: '4px',
                    padding: '10px 16px',
                    borderRadius: '10px',
                    border: 'none',
                    cursor: 'pointer',
                    fontWeight: 600,
                    background: 'var(--accent-primary, #2563eb)',
                    color: '#ffffff',
                  },
                },
                t.t('bridge.retry'),
              ),
            ]
          : createElement(
              'span',
              {
                key: 'loading',
                style: {
                  fontSize: '14px',
                  color: 'var(--text-secondary, #6b7280)',
                },
              },
              t.t('bridge.loading'),
            ),
      ),
    );
  }

  return createElement(BridgeContext.Provider, { value }, children);
}

export function useBridge(): BridgeContextValue {
  const ctx = useContext(BridgeContext);
  if (!ctx) {
    throw new Error('useBridge must be used within a BridgeProvider');
  }
  return ctx;
}

export function useBridgeEvent<K extends BridgeEventName>(
  event: K,
  handler: (payload: BridgeEventMap[K]) => void,
): void {
  const { bridge } = useBridge();
  useEffect(() => bridge.subscribe(event, handler), [bridge, event, handler]);
}
