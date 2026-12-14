import { useCallback, useEffect, useMemo, useState, type KeyboardEvent, type ReactNode } from 'react';
import { createTranslator, getDirection } from '@dictator-liberated/i18n';
import {
  SCREEN_STATE_INVENTORY,
  useBridge,
  type AttentionAlert,
  type ScreenId,
  type TrayStateId,
  type VmPhase,
} from '../../bridge';
import { useMotion } from '../../theme';
import { isWindowBackgrounded } from '../../utils/windowVisibility';
import {
  Badge,
  Button,
  Card,
  ChevronRightIcon,
  CloseXIcon,
  HomeNavIcon,
  Keycap,
  PlayIcon,
  RefreshIcon,
  SegmentedControl,
  StopSquareIcon,
  TrayStackIcon,
  UpdatesDownloadIcon,
  WarningTriangleIcon,
} from '../../components/ui';
import '../s01_s08_styles.css';

export interface TrayPopoverScreenProps {
  readonly open?: boolean;
  readonly standalone?: boolean;
  readonly debugStates?: boolean;
  readonly onClosePopover?: () => void;
  readonly onQuitRequested?: () => void;
}

interface PopoverActionItem {
  readonly id: string;
  readonly label: string;
  readonly icon: ReactNode;
  readonly actionLabel?: string;
  readonly disabled?: boolean;
  readonly primary?: boolean;
  readonly shortcut?: string;
  readonly onSelect: () => void;
}

function resolveStateLabel(state: TrayStateId): string {
  switch (state) {
    case 'stopped':
      return 'Stopped';
    case 'booting':
      return 'Booting';
    case 'running':
      return 'Running';
    case 'attention':
      return 'Attention';
    case 'update-ready':
      return 'Update Ready';
    case 'error':
      return 'Error';
  }
}

function formatVmPhaseLabel(phase: VmPhase, tr: ReturnType<typeof createTranslator>): string {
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

export function TrayPopoverScreen({
  open = true,
  standalone,
  debugStates,
  onClosePopover,
  onQuitRequested,
}: TrayPopoverScreenProps) {
  const { bridge, snapshot, runAction, pushToast } = useBridge();
  const { reducedMotion } = useMotion();
  const tr = useMemo(() => createTranslator(snapshot.locale), [snapshot.locale]);
  const dir = getDirection(snapshot.locale);
  const isRu = snapshot.locale === 'ru';

  const isStandalone =
    standalone ??
    (typeof window !== 'undefined' &&
      new URLSearchParams(window.location.search).get('window') === 'tray_popover');

  const showDebugBar =
    !isStandalone &&
    (debugStates ??
      (import.meta.env.DEV &&
        typeof window !== 'undefined' &&
        new URLSearchParams(window.location.search).get('debug') === '1'));

  const activeState = snapshot.activeStates['screen-tray'];
  const [selectedIndex, setSelectedIndex] = useState(0);
  const [lastRefreshedAt, setLastRefreshedAt] = useState<string>('live');

  const safeRunAction = useCallback(
    (fn: Parameters<typeof runAction>[0]) => {
      return runAction(fn).catch((err: unknown) => {
        pushToast({
          id: `tray-err-${Date.now()}`,
          text: err instanceof Error ? err.message : String(err),
          tone: 'error',
        });
        return null;
      });
    },
    [pushToast, runAction],
  );

  const openMainWindow = useCallback(
    (targetScreen: ScreenId, fallback?: () => void) => {
      const extBridge = bridge as typeof bridge & {
        readonly openMainFromTray?: (screen?: ScreenId) => Promise<void>;
      };
      if (extBridge.openMainFromTray) {
        void extBridge.openMainFromTray(targetScreen).catch((err: unknown) => {
          pushToast({
            id: `tray-open-err-${Date.now()}`,
            text: err instanceof Error ? err.message : String(err),
            tone: 'error',
          });
        });
      } else {
        fallback?.();
      }
    },
    [bridge, pushToast],
  );

  // Skip redundant snapshot polling in Tauri mode (backend pushes events); poll only in preview mode
  useEffect(() => {
    if (!open || bridge.mode === 'tauri') return undefined;
    const tick = () => {
      if (isWindowBackgrounded()) {
        return;
      }
      void bridge
        .getSnapshot()
        .then(() => {
          setLastRefreshedAt(new Date().toISOString().slice(11, 19));
        })
        .catch(() => undefined);
    };
    const timer = window.setInterval(tick, 1500);
    return () => {
      window.clearInterval(timer);
    };
  }, [open, bridge]);

  const effectiveAttention: AttentionAlert | null = snapshot.attentionAlert;

  const installedPluginsCount = useMemo(() => {
    const vmInstalled = snapshot.plugins.vmServices.filter((s) => s.installed).length;
    const addonsInstalled = snapshot.plugins.vmAddons.filter((a) => a.installed).length;
    return vmInstalled + addonsInstalled;
  }, [snapshot.plugins]);

  const activeProviderLabel = useMemo(() => {
    const activeAcc = snapshot.models.accounts.find(
      (a) => a.active || a.id === snapshot.models.activeProviderId,
    );
    return activeAcc?.displayName ?? tr.t('model.statusDisconnected');
  }, [snapshot.models, tr]);

  const messagingSummary =
    snapshot.botFather.pairingSeal === 'Paired' || snapshot.mtproto.authStep === 'connected'
      ? isRu
        ? 'Telegram подключён'
        : 'Telegram Connected'
      : snapshot.botFather.tokenConfigured
        ? isRu
          ? 'Нужна настройка Telegram'
          : 'Telegram Setup Needed'
        : isRu
          ? 'Telegram выкл.'
          : 'Telegram Off';

  const actionItems: readonly PopoverActionItem[] = useMemo(() => {
    const base: PopoverActionItem[] = [];
    if (activeState === 'stopped') {
      base.push({
        id: 'start-agent',
        label: tr.t('tray.action.startAgent'),
        icon: <PlayIcon size={14} />,
        actionLabel: tr.t('common.start'),
        primary: true,
        onSelect: () => {
          void safeRunAction((b) => b.startVm()).then((res) => {
            if (res) {
              pushToast({
                id: `tray-vm-start-${Date.now()}`,
                text: tr.t('toast.vmStarted'),
                tone: 'success',
              });
            }
          });
        },
      });
    } else if (activeState === 'booting') {
      base.push({
        id: 'booting-agent',
        label: tr.t('tray.desc.bootRetry'),
        icon: <RefreshIcon size={14} />,
        actionLabel: formatVmPhaseLabel(snapshot.vm.phase, tr),
        disabled: true,
        onSelect: () => {},
      });
    } else if (activeState === 'error') {
      base.push({
        id: 'retry-start',
        label: tr.t('tray.action.retryStart'),
        icon: <PlayIcon size={14} />,
        actionLabel: tr.t('common.retry'),
        primary: true,
        onSelect: () => {
          void safeRunAction((b) => b.startVm()).then((res) => {
            if (res) {
              pushToast({
                id: `tray-vm-start-${Date.now()}`,
                text: tr.t('toast.vmStarted'),
                tone: 'success',
              });
            }
          });
        },
      });
    } else {
      base.push({
        id: 'stop-agent',
        label: tr.t('tray.action.stopAgent'),
        icon: <StopSquareIcon size={14} />,
        actionLabel: tr.t('common.stop'),
        onSelect: () => {
          void safeRunAction((b) => b.stopVm()).then((res) => {
            if (res) {
              pushToast({
                id: `tray-vm-stop-${Date.now()}`,
                text: tr.t('toast.vmStopped'),
                tone: 'info',
              });
            }
          });
        },
      });
    }

    base.push({
      id: 'open-settings',
      label: tr.t('tray.action.openSettings'),
      icon: <HomeNavIcon size={14} />,
      actionLabel: tr.t('common.open'),
      onSelect: () => {
        openMainWindow('screen-home', () => {
          void safeRunAction((b) =>
            b.navigate('screen-home', activeState === 'error' ? 'error-recovery' : 'step3-ready'),
          );
        });
      },
    });

    if (activeState === 'update-ready') {
      base.push({
        id: 'restart-update',
        label: tr
          .t('tray.action.restartUpdate', {
            version: snapshot.updates.appUpdateAvailable ?? '',
          })
          .trim(),
        icon: <UpdatesDownloadIcon size={14} />,
        actionLabel: tr.t('common.restart'),
        primary: true,
        onSelect: () => {
          if (snapshot.updates.stagedReadyToRestart) {
            void safeRunAction(() => bridge.installAppUpdate());
          } else {
            openMainWindow('screen-updates');
          }
        },
      });
    } else {
      base.push({
        id: 'check-updates',
        label: tr.t('tray.action.checkUpdates'),
        icon: <UpdatesDownloadIcon size={14} />,
        actionLabel: tr.t('common.check'),
        disabled: activeState === 'booting',
        onSelect: () => {
          void safeRunAction((b) => b.checkUpdates()).then((res) => {
            if (res) {
              pushToast({
                id: `tray-upd-${Date.now()}`,
                text: res.updates.appUpdateAvailable
                  ? tr.t('toast.updatesChecked')
                  : tr.t('toast.upToDate'),
                tone: 'info',
              });
            }
            openMainWindow('screen-updates');
          });
        },
      });
    }

    base.push({
      id: 'quit-app',
      label: tr.t('tray.action.quit'),
      icon: <CloseXIcon size={14} />,
      shortcut: 'Ctrl+Q',
      onSelect: () => {
        if (onQuitRequested) {
          onQuitRequested();
        } else if (bridge.quitApp) {
          void bridge.quitApp().catch((err: unknown) => {
            pushToast({
              id: `tray-quit-err-${Date.now()}`,
              text: err instanceof Error ? err.message : String(err),
              tone: 'error',
            });
          });
        } else {
          pushToast({
            id: 'tray-quit-preview',
            text: tr.t('tray.action.quit'),
            tone: 'info',
          });
        }
      },
    });

    return base;
  }, [
    activeState,
    snapshot.vm.phase,
    snapshot.updates.appUpdateAvailable,
    snapshot.updates.stagedReadyToRestart,
    tr,
    safeRunAction,
    openMainWindow,
    onQuitRequested,
    bridge,
    pushToast,
  ]);

  const handleKeyDown = useCallback(
    (evt: KeyboardEvent<HTMLDivElement>) => {
      if (evt.key === 'ArrowDown') {
        evt.preventDefault();
        setSelectedIndex((prev) => (prev + 1) % actionItems.length);
      } else if (evt.key === 'ArrowUp') {
        evt.preventDefault();
        setSelectedIndex((prev) => (prev - 1 + actionItems.length) % actionItems.length);
      } else if (evt.key === 'Escape') {
        evt.preventDefault();
        onClosePopover?.();
        setSelectedIndex(0);
      } else if (evt.key === 'Enter' || evt.key === ' ') {
        if (evt.target instanceof HTMLButtonElement) {
          return;
        }
        const target = actionItems[selectedIndex];
        if (target && !target.disabled) {
          evt.preventDefault();
          target.onSelect();
        }
      }
    },
    [actionItems, selectedIndex, onClosePopover],
  );

  const headerTitle =
    activeState === 'stopped'
      ? tr.t('tray.state.stopped')
      : activeState === 'booting'
        ? snapshot.vm.bootStageLabel?.trim() || formatVmPhaseLabel(snapshot.vm.phase, tr)
        : activeState === 'running'
          ? tr.t('tray.state.running')
          : activeState === 'attention'
            ? tr.t('tray.state.attention')
            : activeState === 'update-ready'
              ? tr.t('tray.state.updateReady')
              : tr.t('tray.state.error');

  const dotClass =
    activeState === 'running' || activeState === 'update-ready'
      ? 'is-ready'
      : activeState === 'booting'
        ? 'is-booting'
        : activeState === 'attention'
          ? 'is-attention'
          : activeState === 'error'
            ? 'is-error'
            : '';

  const popoverCard = (
    <div
      className="sen-tray-popover motion-panel"
      role="menu"
      aria-label={tr.t('nav.screen.tray')}
      tabIndex={0}
      data-layer="TrayPopoverCard"
      data-testid="tray-popover-card"
      style={isStandalone ? { width: '100%', maxWidth: 360 } : undefined}
      onKeyDown={handleKeyDown}
    >
      <div style={{ display: 'flex', alignItems: 'flex-start', justifyContent: 'space-between', gap: 10 }}>
        <div style={{ display: 'flex', alignItems: 'center', gap: 8, minWidth: 0 }}>
          <span className={`sen-tray-dot ${dotClass}`} aria-hidden="true" />
          <div style={{ minWidth: 0 }}>
            <div style={{ fontSize: 13.5, fontWeight: 700 }}>{headerTitle}</div>
            <div style={{ fontSize: 11.5, color: 'var(--text-secondary)' }}>
              {activeState === 'booting'
                ? formatVmPhaseLabel(snapshot.vm.phase, tr)
                : activeState === 'attention' && effectiveAttention
                  ? tr.t('tray.desc.attentionPriority', {
                      priority: effectiveAttention.priority,
                      reason: effectiveAttention.title,
                    })
                  : activeState === 'update-ready'
                    ? tr.t('tray.desc.stagedUpdate')
                    : activeState === 'error'
                      ? tr.t('tray.desc.bootHalted')
                      : tr.t('tray.desc.messagingAndModel', {
                          messaging: messagingSummary,
                          model: activeProviderLabel,
                        })}
            </div>
          </div>
        </div>
      </div>

      <div className="sen-stat-tiles" data-layer="TrayStatTiles">
        <button
          type="button"
          className="sen-stat-tile"
          data-testid="tray-stat-requests"
          onClick={() => {
            openMainWindow('screen-model', () => {
              void safeRunAction((b) => b.navigate('screen-model', 'quota-eval'));
            });
          }}
        >
          <span className="sen-stat-tile-val">
            <bdi dir="ltr">
              {snapshot.models.dailyRequestsUsed} / {snapshot.models.dailyQuotaLimit}
            </bdi>
          </span>
          <span className="sen-stat-tile-lbl">{tr.t('tray.stat.dailyRequests')}</span>
        </button>
        <button
          type="button"
          className="sen-stat-tile"
          data-testid="tray-stat-plugins"
          onClick={() => {
            openMainWindow('screen-plugins', () => {
              void safeRunAction((b) => b.navigate('screen-plugins', 'install-progress'));
            });
          }}
        >
          <span className="sen-stat-tile-val">
            <bdi dir="ltr">{installedPluginsCount}</bdi>
          </span>
          <span className="sen-stat-tile-lbl">{tr.t('tray.stat.plugins')}</span>
        </button>
        <button
          type="button"
          className="sen-stat-tile"
          data-testid="tray-stat-memories"
          onClick={() => {
            openMainWindow('screen-memory', () => {
              void safeRunAction((b) => b.navigate('screen-memory', 'saved-memories'));
            });
          }}
        >
          <span className="sen-stat-tile-val">
            <bdi dir="ltr">{snapshot.memory.savedMemories.length}</bdi>
          </span>
          <span className="sen-stat-tile-lbl">{tr.t('tray.stat.memories')}</span>
        </button>
      </div>

      {((activeState === 'attention' && effectiveAttention !== null) || activeState === 'error') && (
        <Card variant={activeState === 'error' ? 'danger' : 'alert'}>
          <div style={{ display: 'flex', alignItems: 'flex-start', justifyContent: 'space-between', gap: 8 }}>
            <div style={{ display: 'flex', flexDirection: 'column', gap: 3, minWidth: 0 }}>
              <div style={{ display: 'flex', alignItems: 'center', gap: 6, fontSize: 12.5, fontWeight: 700 }}>
                <WarningTriangleIcon size={14} />
                <span>
                  {activeState === 'error'
                    ? tr.t('tray.desc.vmHaltedSummary')
                    : effectiveAttention?.title ?? tr.t('tray.state.attention')}
                </span>
              </div>
              <span style={{ fontSize: 11.5, color: 'var(--text-secondary)' }}>
                {effectiveAttention?.detail ?? tr.t('tray.desc.bootHalted')}
              </span>
            </div>
            <Button
              size="sm"
              variant="primary"
              icon={<ChevronRightIcon size={14} />}
              data-testid="tray-attention-inspect-btn"
              onClick={() => {
                const target: ScreenId =
                  activeState === 'error'
                    ? 'screen-home'
                    : effectiveAttention?.targetScreen ?? 'screen-home';
                const targetState =
                  activeState === 'error'
                    ? 'error-recovery'
                    : effectiveAttention?.targetState ?? 'fresh';
                openMainWindow(target, () => {
                  void safeRunAction((b) => b.navigate(target, targetState));
                });
              }}
            >
              {activeState === 'error' ? tr.t('common.inspect') : tr.t('common.review')}
            </Button>
          </div>
        </Card>
      )}

      <div
        className="sen-tray-action-list"
        data-layer="TrayPrimaryActions"
        data-testid="tray-action-list"
      >
        {actionItems.map((item, idx) => {
          const isSelected = idx === selectedIndex;
          return (
            <button
              key={item.id}
              type="button"
              role="menuitem"
              disabled={item.disabled}
              data-testid={`tray-action-${item.id}`}
              className={['sen-tray-action-row', isSelected ? 'is-selected' : '']
                .filter(Boolean)
                .join(' ')}
              onFocus={() => {
                setSelectedIndex(idx);
              }}
              onMouseEnter={() => {
                setSelectedIndex(idx);
              }}
              onClick={() => {
                setSelectedIndex(idx);
                if (!item.disabled) {
                  item.onSelect();
                }
              }}
            >
              <span style={{ display: 'inline-flex', alignItems: 'center', gap: 8, minWidth: 0 }}>
                <span style={{ display: 'inline-flex', alignItems: 'center', color: 'var(--text-secondary)', flexShrink: 0 }}>
                  {item.icon}
                </span>
                <span>{item.label}</span>
              </span>
              {item.shortcut ? (
                <Keycap>{item.shortcut}</Keycap>
              ) : item.actionLabel ? (
                <span
                  style={{
                    fontSize: 11.5,
                    fontWeight: 600,
                    color: item.primary ? 'var(--text-primary)' : 'var(--text-secondary)',
                  }}
                >
                  {item.actionLabel}
                </span>
              ) : null}
            </button>
          );
        })}
      </div>
    </div>
  );

  if (isStandalone) {
    return (
      <div
        data-layer="Screen_SystemTrayPopover"
        data-state={activeState}
        data-testid="screen-tray"
        dir={dir}
        lang={snapshot.locale}
        style={{ padding: 6 }}
      >
        {popoverCard}
      </div>
    );
  }

  return (
    <div
      className="sen-screen-root"
      data-layer="Screen_SystemTrayPopover"
      data-state={activeState}
      data-testid="screen-tray"
      dir={dir}
      lang={snapshot.locale}
    >
      {showDebugBar ? (
        <div className="sen-screen-statebar">
          <span className="sen-screen-statebar-title">
            <TrayStackIcon size={15} />
            <span>{tr.t('nav.screen.tray')}</span>
            <Badge mono>{activeState}</Badge>
            <Badge mono data-testid="tray-refresh-badge">
              1.5s · <bdi dir="ltr">{lastRefreshedAt}</bdi>
            </Badge>
          </span>
          <SegmentedControl
            ariaLabel="Tray state selector"
            value={activeState}
            data-testid="tray-state-switcher"
            onChange={(next) => {
              void safeRunAction((b) => b.setScreenState('screen-tray', next));
            }}
            options={SCREEN_STATE_INVENTORY['screen-tray'].map((s) => ({
              value: s,
              label: resolveStateLabel(s),
            }))}
          />
        </div>
      ) : null}

      <div className="sen-tray-scene" data-layer={`TrayScene_${activeState}`}>
        <div className="sen-tray-menubar" data-layer="OSTrayBar">
          <span>{tr.t('nav.screen.tray')}</span>
          <div style={{ display: 'inline-flex', alignItems: 'center', gap: 8 }}>
            <div
              className={`sen-tray-glyph ${
                activeState === 'update-ready' && !reducedMotion ? 'is-hop' : ''
              }`}
              data-testid="tray-os-glyph"
            >
              <span className={`sen-tray-dot ${dotClass}`} aria-hidden="true" />
              <span>Dictator</span>
            </div>
            {activeState === 'running' ? (
              <div className="sen-tray-glyph" title="Recording-only equalizer icon preview">
                <span className="sen-tray-eq" aria-hidden="true">
                  <span className="sen-tray-eq-bar" style={{ height: 6 }} />
                  <span className="sen-tray-eq-bar" style={{ height: 12 }} />
                  <span className="sen-tray-eq-bar" style={{ height: 8 }} />
                  <span className="sen-tray-eq-bar" style={{ height: 13 }} />
                </span>
              </div>
            ) : null}
          </div>
        </div>

        {popoverCard}
      </div>
    </div>
  );
}
