import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react';
import { createTranslator, getDirection } from '@dictator-liberated/i18n';
import {
  SCREEN_STATE_INVENTORY,
  useBridge,
  type AppSnapshot,
  type ComputerStateId,
  type VmPhase,
} from '../../bridge';
import { VmVncViewport } from '../../components/vnc/VmVncViewport';
import { isWindowBackgrounded } from '../../utils/windowVisibility';
import {
  ActivityIcon,
  AnchoredMenuPortal,
  Badge,
  Button,
  Card,
  ComputerVmIcon,
  CopyIcon,
  DownloadErrorBanner,
  FolderIcon,
  HardDriveIcon,
  HistoryIcon,
  Meter,
  MoreHorizontalIcon,
  PackageIcon,
  PlayIcon,
  PlusIcon,
  RefreshIcon,
  SectionHeader,
  SegmentedControl,
  SelectMenu,
  SettingRow,
  SlidersIcon,
  SparkleCpuIcon,
  Stepper,
  StopSquareIcon,
  Tabs,
  TerminalIcon,
  TextInput,
  TrashIcon,
  UpdatesDownloadIcon,
  WarningTriangleIcon,
} from '../../components/ui';
import '../s01_s08_styles.css';
import {
  classifyDownloadError,
  extractWorkspaceErrorFromSnapshot,
  isComponentStrictlyInstalled,
} from '../../utils/downloadErrors';

type ComputerTab = 'overview' | 'desktop' | 'activity';

function tabForState(state: ComputerStateId): ComputerTab {
  if (state === 'activity-log') return 'activity';
  if (
    state === 'desktop-not-installed' ||
    state === 'takeover-active' ||
    state === 'passive-thumbnail'
  ) {
    return 'desktop';
  }
  return 'overview';
}

function resolveComputerStateLabel(state: ComputerStateId): string {
  switch (state) {
    case 'running-stats':
      return 'Stats';
    case 'local-storage':
      return 'Local Storage';
    case 'external-migration':
      return 'Migration';
    case 'snapshot-reset':
      return 'Snapshots';
    case 'desktop-not-installed':
      return 'No Desktop';
    case 'takeover-active':
      return 'Takeover';
    case 'passive-thumbnail':
      return 'Passive';
    case 'activity-log':
      return 'Activity';
  }
}

function formatUptime(seconds: number): string {
  const h = Math.floor(seconds / 3600);
  const m = Math.floor((seconds % 3600) / 60);
  const s = seconds % 60;
  return `${String(h).padStart(2, '0')}:${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`;
}

function formatVmPhase(phase: VmPhase, tr: ReturnType<typeof createTranslator>): string {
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

function isDebugEnabled(propOverride?: boolean): boolean {
  if (propOverride !== undefined) return propOverride;
  if (!import.meta.env.DEV || typeof window === 'undefined') return false;
  return new URLSearchParams(window.location.search).get('debug') === '1';
}

interface TtyEntry {
  readonly id: string;
  readonly prompt: string;
  readonly command: string;
  readonly stdout: string;
  readonly stderr: string;
  readonly exitCode: number;
}

const ANSI_ESCAPE_REGEX = new RegExp(`${String.fromCharCode(27)}\\[[0-9;?]*[ -/]*[@-~]`, 'g');

function stripAnsi(text: string): string {
  return text.replace(ANSI_ESCAPE_REGEX, '');
}

function formatTtyPrompt(user: string, cwd: string): string {
  const shortCwd =
    cwd === `/home/${user}`
      ? '~'
      : cwd.startsWith(`/home/${user}/`)
        ? `~/${cwd.slice(`/home/${user}/`.length)}`
        : cwd || '~';
  return `${user}@vm:${shortCwd}$`;
}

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

export interface ComputerStorageScreenProps {
  readonly debugStates?: boolean;
}

export function ComputerStorageScreen({ debugStates }: ComputerStorageScreenProps = {}) {
  const { bridge, snapshot, runAction, pushToast } = useBridge();
  const tr = useMemo(() => createTranslator(snapshot.locale), [snapshot.locale]);
  const dir = getDirection(snapshot.locale);
  const showDebugBar = isDebugEnabled(debugStates);

  const activeState = snapshot.activeStates['screen-computer'];
  const activeTab = tabForState(activeState);
  const vm = snapshot.vm;

  const [vmMenuOpen, setVmMenuOpen] = useState(false);
  const [pkgSource, setPkgSource] = useState<'apt' | 'pip'>('apt');
  const [pkgInput, setPkgInput] = useState('');
  const [migratePath, setMigratePath] = useState('/mnt/external-ssd/dictator-liberated-vm');
  const [consoleCmd, setConsoleCmd] = useState('');
  const [consoleCleared, setConsoleCleared] = useState(false);
  const [activityFilter, setActivityFilter] = useState('');
  const [statsTick, setStatsTick] = useState(0);
  const [sharedBusyId, setSharedBusyId] = useState<string | null>(null);
  const [sharedDropActive, setSharedDropActive] = useState(false);
  const [copiedGuestPath, setCopiedGuestPath] = useState<string | null>(null);

  // Interactive VM `dictator-liberated` TTY state
  const [ttyInput, setTtyInput] = useState('');
  const [ttyCwd, setTtyCwd] = useState('/home/dictator-liberated');
  const [ttyUser, setTtyUser] = useState('dictator-liberated');
  const [ttyBusy, setTtyBusy] = useState(false);
  const [ttyEntries, setTtyEntries] = useState<readonly TtyEntry[]>([]);
  const [ttyHistory, setTtyHistory] = useState<readonly string[]>([]);
  const [ttyHistoryIdx, setTtyHistoryIdx] = useState<number>(-1);

  const vmMenuBtnRef = useRef<HTMLButtonElement | null>(null);
  const ttyOutputRef = useRef<HTMLDivElement | null>(null);
  const ttyInputRef = useRef<HTMLInputElement | null>(null);
  const desktopAttachRequestedRef = useRef(false);
  const desktopAddon = snapshot.plugins.vmAddons.find((a) => a.id === 'desktop');
  const isDesktopInstalled = isComponentStrictlyInstalled(desktopAddon, vm.desktopInstalled);
  const vmDownloadError = extractWorkspaceErrorFromSnapshot(snapshot);
  const desktopWsBridgeUrl = getDesktopWsBridgeUrl(vm);

  useEffect(() => {
    const showDesktopViewport =
      activeTab === 'desktop' &&
      isDesktopInstalled &&
      (activeState === 'takeover-active' || activeState === 'passive-thumbnail');
    if (!showDesktopViewport || vm.phase !== 'Ready') {
      desktopAttachRequestedRef.current = false;
      return;
    }
    if (desktopWsBridgeUrl || desktopAttachRequestedRef.current) {
      return;
    }
    desktopAttachRequestedRef.current = true;
    void runAction((b) => invokeAttachDesktopViewport(b) ?? Promise.resolve(snapshot)).catch(
      () => undefined,
    );
  }, [
    activeTab,
    activeState,
    isDesktopInstalled,
    vm.phase,
    desktopWsBridgeUrl,
    runAction,
    snapshot,
  ]);

  const handleActionError = (err: unknown) => {
    pushToast({
      id: `computer-err-${Date.now()}`,
      text: err instanceof Error ? err.message : String(err),
      tone: 'error',
    });
  };

  // 5s visibility-gated stats poller on Overview tab; 1.5s log tailer on Activity tab (browser preview only)
  useEffect(() => {
    if (bridge.mode === 'tauri') return undefined;
    const intervalMs = activeTab === 'activity' ? 1500 : activeTab === 'overview' ? 5000 : null;
    if (!intervalMs) return undefined;
    const timer = window.setInterval(() => {
      if (isWindowBackgrounded()) {
        return;
      }
      void bridge
        .getSnapshot()
        .then(() => {
          setStatsTick((t) => t + 1);
        })
        .catch(() => undefined);
    }, intervalMs);
    return () => {
      window.clearInterval(timer);
    };
  }, [activeTab, bridge]);

  const handleTabChange = (tab: ComputerTab) => {
    if (tab === 'overview') {
      void runAction((b) => b.setScreenState('screen-computer', 'running-stats')).catch(handleActionError);
    } else if (tab === 'desktop') {
      void runAction((b) =>
        b.setScreenState(
          'screen-computer',
          isDesktopInstalled ? (vm.desktopTakeoverActive ? 'takeover-active' : 'passive-thumbnail') : 'desktop-not-installed',
        ),
      ).catch(handleActionError);
    } else {
      void runAction((b) => b.setScreenState('screen-computer', 'activity-log')).catch(handleActionError);
    }
  };

  const filteredActivity = useMemo(() => {
    const lines = vm.activityLines.slice(-400);
    const q = activityFilter.trim().toLowerCase();
    if (!q) return lines;
    return lines.filter((line) => line.toLowerCase().includes(q));
  }, [vm.activityLines, activityFilter]);

  const maxCpuAllowed = Math.max(1, vm.maxHostCpus - 1);
  const maxRamAllowed = Math.max(2048, Math.floor(vm.maxHostRamMb * 0.75));
  const displayedConsoleLines = consoleCleared ? [] : vm.consoleLines.slice(-200);
  const sharedFolders = vm.sharedFolders ?? [];
  const sharedFoldersPendingRestart = Boolean(vm.sharedFoldersPendingRestart);
  const isRu = snapshot.locale.toLowerCase().startsWith('ru');

  const handlePickSharedFolder = async () => {
    if (sharedBusyId || typeof bridge.pickVmSharedFolder !== 'function' || typeof bridge.addVmSharedFolder !== 'function') {
      return;
    }
    setSharedBusyId('__pick__');
    try {
      const picked = await bridge.pickVmSharedFolder();
      if (!picked) return;
      await runAction((b) =>
        b.addVmSharedFolder
          ? b.addVmSharedFolder({ hostPath: picked, readOnly: false })
          : Promise.resolve(snapshot),
      );
      pushToast({
        id: `shared-add-${Date.now()}`,
        text: isRu
          ? vm.phase === 'Ready'
            ? 'Папка добавлена. Перезапустите VM, чтобы примонтировать её.'
            : 'Папка добавлена — будет примонтирована при запуске VM.'
          : vm.phase === 'Ready'
            ? 'Folder added. Restart the VM to mount it.'
            : 'Folder added — it will mount when the VM starts.',
        tone: 'info',
      });
    } catch (err) {
      handleActionError(err);
    } finally {
      setSharedBusyId(null);
    }
  };

  const handleDropSharedPaths = async (paths: readonly string[]) => {
    if (paths.length === 0 || typeof bridge.addVmSharedFolder !== 'function') return;
    setSharedBusyId('__drop__');
    let added = 0;
    try {
      for (const hostPath of paths) {
        try {
          await runAction((b) =>
            b.addVmSharedFolder
              ? b.addVmSharedFolder({ hostPath, readOnly: false })
              : Promise.resolve(snapshot),
          );
          added += 1;
        } catch (err) {
          handleActionError(err);
        }
      }
      if (added > 0) {
        pushToast({
          id: `shared-drop-${Date.now()}`,
          text: isRu
            ? added === 1
              ? 'Папка добавлена в общие директории VM.'
              : `Добавлено папок: ${added}.`
            : added === 1
              ? 'Folder added to VM shared directories.'
              : `Added ${added} folders to VM shared directories.`,
          tone: 'info',
        });
      }
    } finally {
      setSharedBusyId(null);
    }
  };

  const copiedGuestTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (copiedGuestTimerRef.current !== null) {
        window.clearTimeout(copiedGuestTimerRef.current);
      }
    };
  }, []);

  const handleCopyGuestPath = (guestPath: string) => {
    if (typeof navigator !== 'undefined' && typeof navigator.clipboard.writeText === 'function') {
      void navigator.clipboard.writeText(guestPath).catch(() => undefined);
    }
    setCopiedGuestPath(guestPath);
    if (copiedGuestTimerRef.current !== null) {
      window.clearTimeout(copiedGuestTimerRef.current);
    }
    copiedGuestTimerRef.current = window.setTimeout(() => {
      copiedGuestTimerRef.current = null;
      setCopiedGuestPath((prev) => (prev === guestPath ? null : prev));
    }, 1600);
    pushToast({
      id: `shared-copy-${Date.now()}`,
      text: isRu ? `Путь скопирован: ${guestPath}` : `Copied VM path: ${guestPath}`,
      tone: 'info',
    });
  };

  const dropSharedPathsRef = useRef(handleDropSharedPaths);
  dropSharedPathsRef.current = handleDropSharedPaths;

  // Native Tauri drag-and-drop for host folders on the Computer Overview tab
  useEffect(() => {
    if (bridge.mode !== 'tauri' || activeTab !== 'overview' || activeState !== 'running-stats') {
      setSharedDropActive(false);
      return undefined;
    }
    const effectState = { cancelled: false };
    const isCancelled = () => effectState.cancelled;
    let unlisten: (() => void) | null = null;
    void import('@tauri-apps/api/webview')
      .then(async ({ getCurrentWebview }) => {
        if (isCancelled()) return;
        const stop = await getCurrentWebview().onDragDropEvent((event) => {
          if (isCancelled()) return;
          const payload = event.payload;
          if (payload.type === 'enter' || payload.type === 'over') {
            setSharedDropActive(true);
          } else if (payload.type === 'leave') {
            setSharedDropActive(false);
          } else {
            setSharedDropActive(false);
            if (Array.isArray(payload.paths) && payload.paths.length > 0) {
              void dropSharedPathsRef.current(payload.paths);
            }
          }
        });
        if (isCancelled()) {
          stop();
        } else {
          unlisten = stop;
        }
      })
      .catch(() => undefined);
    return () => {
      effectState.cancelled = true;
      setSharedDropActive(false);
      if (unlisten) unlisten();
    };
  }, [bridge.mode, activeTab, activeState]);

  const desktopInstall =
    snapshot.plugins.activeInstall?.addonId === 'desktop'
      ? snapshot.plugins.activeInstall
      : null;

  const isSetupPaused = Boolean(snapshot.provisioning.paused);
  const isSetupActive =
    !isSetupPaused &&
    (snapshot.provisioning.active ||
      vm.phase === 'Provisioning' ||
      vm.phase === 'Starting' ||
      vm.phase === 'InstallingPlugin' ||
      snapshot.plugins.activeInstall !== null);
  const showSetupBanner = isSetupActive || isSetupPaused;
  const setupProgressPct = snapshot.plugins.activeInstall
    ? Math.round(snapshot.plugins.activeInstall.progressPercent)
    : snapshot.provisioning.progressFraction > 0
      ? Math.round(snapshot.provisioning.progressFraction * 100)
      : vm.bootProgressPercent ?? 0;

  useEffect(() => {
    if (!ttyOutputRef.current) return;
    ttyOutputRef.current.scrollTop = ttyOutputRef.current.scrollHeight;
  }, [ttyEntries.length]);

  const handleTtyRun = async (rawCommand?: string) => {
    const command = (rawCommand ?? ttyInput).trim();
    if (!command || ttyBusy) return;
    if (command === 'clear') {
      setTtyInput('');
      setTtyEntries([]);
      setTtyHistory((prev) => [...prev, command].slice(-100));
      setTtyHistoryIdx(-1);
      return;
    }
    const promptBefore = formatTtyPrompt(ttyUser, ttyCwd);
    setTtyBusy(true);
    setTtyInput('');
    setTtyHistory((prev) => [...prev, command].slice(-100));
    setTtyHistoryIdx(-1);

    try {
      if (typeof bridge.vmTtyExec === 'function') {
        const res = await bridge.vmTtyExec(command, ttyCwd);
        setTtyCwd(res.cwd || ttyCwd);
        setTtyUser(res.user || 'dictator-liberated');
        setTtyEntries((prev) => [
          ...prev.slice(-199),
          {
            id: `tty-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
            prompt: promptBefore,
            command,
            stdout: stripAnsi(res.stdout),
            stderr: stripAnsi(res.stderr),
            exitCode: res.exitCode,
          },
        ]);
      } else {
        const nextSnap = await runAction((b) => b.execVmConsole(command));
        const lastLine = nextSnap.vm.consoleLines[nextSnap.vm.consoleLines.length - 1] ?? '';
        setTtyEntries((prev) => [
          ...prev.slice(-199),
          {
            id: `tty-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
            prompt: promptBefore,
            command,
            stdout: stripAnsi(lastLine),
            stderr: '',
            exitCode: 0,
          },
        ]);
      }
    } catch (err: unknown) {
      const msg = err instanceof Error ? err.message : String(err);
      setTtyEntries((prev) => [
        ...prev.slice(-199),
        {
          id: `tty-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
          prompt: promptBefore,
          command,
          stdout: '',
          stderr: msg,
          exitCode: 1,
        },
      ]);
    } finally {
      setTtyBusy(false);
    }
  };

  const handleTtyReset = async () => {
    setTtyEntries([]);
    setTtyHistoryIdx(-1);
    if (typeof bridge.vmTtyReset === 'function') {
      try {
        const res = await bridge.vmTtyReset();
        setTtyCwd(res.cwd || '/home/dictator-liberated');
        setTtyUser(res.user || 'dictator-liberated');
      } catch (err) {
        handleActionError(err);
      }
    } else {
      setTtyCwd('/home/dictator-liberated');
      setTtyUser('dictator-liberated');
    }
  };

  const handleTtyKeyDown = (evt: KeyboardEvent<HTMLInputElement>) => {
    if (evt.key === 'Enter') {
      evt.preventDefault();
      void handleTtyRun();
      return;
    }
    if (evt.ctrlKey && evt.key.toLowerCase() === 'l') {
      evt.preventDefault();
      setTtyEntries([]);
      return;
    }
    if (evt.ctrlKey && evt.key.toLowerCase() === 'c') {
      evt.preventDefault();
      const interrupted = ttyInput.trim();
      const promptBefore = formatTtyPrompt(ttyUser, ttyCwd);
      setTtyEntries((prev) => [
        ...prev.slice(-199),
        {
          id: `tty-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
          prompt: promptBefore,
          command: interrupted ? `${interrupted}^C` : '^C',
          stdout: '',
          stderr: '',
          exitCode: 130,
        },
      ]);
      setTtyInput('');
      setTtyHistoryIdx(-1);
      return;
    }
    if (evt.key === 'ArrowUp') {
      if (ttyHistory.length === 0) return;
      evt.preventDefault();
      const nextIdx =
        ttyHistoryIdx === -1 ? ttyHistory.length - 1 : Math.max(0, ttyHistoryIdx - 1);
      setTtyHistoryIdx(nextIdx);
      setTtyInput(ttyHistory[nextIdx] ?? '');
      return;
    }
    if (evt.key === 'ArrowDown') {
      if (ttyHistoryIdx === -1) return;
      evt.preventDefault();
      if (ttyHistoryIdx >= ttyHistory.length - 1) {
        setTtyHistoryIdx(-1);
        setTtyInput('');
      } else {
        const nextIdx = ttyHistoryIdx + 1;
        setTtyHistoryIdx(nextIdx);
        setTtyInput(ttyHistory[nextIdx] ?? '');
      }
    }
  };

  return (
    <div
      className="sen-screen-root"
      data-layer="Screen_ComputerStorageDesktop"
      data-state={activeState}
      data-testid="screen-computer"
      dir={dir}
      lang={snapshot.locale}
    >
      {showDebugBar ? (
        <div className="sen-screen-statebar">
          <span className="sen-screen-statebar-title">
            <ComputerVmIcon size={15} />
            <span>{tr.t('nav.screen.computer')}</span>
            <Badge mono>{activeState}</Badge>
            <Badge mono data-testid="computer-poll-badge">
              {activeTab === 'activity' ? '1.5s' : '5s'} · #{statsTick}
            </Badge>
          </span>
          <SegmentedControl
            ariaLabel="Computer state selector"
            value={activeState}
            data-testid="computer-state-switcher"
            onChange={(next) => {
              void runAction((b) => b.setScreenState('screen-computer', next)).catch(handleActionError);
            }}
            options={SCREEN_STATE_INVENTORY['screen-computer'].map((s) => ({
              value: s,
              label: resolveComputerStateLabel(s),
            }))}
          />
        </div>
      ) : null}

      {/* 3 Top Tabs + VM Overflow Menu */}
      <div style={{ display: 'flex', flexWrap: 'wrap', alignItems: 'center', justifyContent: 'space-between', gap: 10 }}>
        <Tabs<ComputerTab>
          ariaLabel="Computer sections"
          value={activeTab}
          onChange={handleTabChange}
          items={[
            { id: 'overview', label: tr.t('computer.tab.overview') },
            { id: 'desktop', label: tr.t('computer.tab.desktop') },
            { id: 'activity', label: tr.t('computer.tab.activity'), badge: filteredActivity.length },
          ]}
        />

        <div className="sen-overflow-wrap">
          <Button
            ref={vmMenuBtnRef}
            size="sm"
            aria-label="VM actions"
            aria-expanded={vmMenuOpen}
            icon={<MoreHorizontalIcon size={15} />}
            data-testid="computer-vm-menu-btn"
            onClick={() => {
              setVmMenuOpen((o) => !o);
            }}
          />
          <AnchoredMenuPortal
            open={vmMenuOpen}
            anchorRef={vmMenuBtnRef}
            onClose={() => {
              setVmMenuOpen(false);
            }}
            align="end"
            minWidth={210}
            className="sen-overflow-menu sen-overflow-menu--portal"
            role="menu"
          >
            <button
              type="button"
              role="menuitem"
              className="sen-overflow-item"
              onClick={() => {
                setVmMenuOpen(false);
                void runAction((b) => b.restartVm())
                  .then(() => {
                    pushToast({
                      id: `vm-restart-${Date.now()}`,
                      text: tr.t('toast.vmRestarted'),
                      tone: 'success',
                    });
                  })
                  .catch(handleActionError);
              }}
            >
              <span>{tr.t('common.restart')} VM</span>
              <RefreshIcon size={14} />
            </button>
            <button
              type="button"
              role="menuitem"
              className="sen-overflow-item"
              onClick={() => {
                setVmMenuOpen(false);
                void runAction((b) => b.resetVmDisk())
                  .then(() => {
                    pushToast({
                      id: `vm-reset-${Date.now()}`,
                      text: tr.t('toast.settingsSaved'),
                      tone: 'success',
                    });
                  })
                  .catch(handleActionError);
              }}
            >
              <span>{isRu ? 'Сбросить рабочий диск' : 'Reset working disk'}</span>
              <HistoryIcon size={14} />
            </button>
            <button
              type="button"
              role="menuitem"
              className="sen-overflow-item"
              onClick={() => {
                setVmMenuOpen(false);
                void runAction((b) => b.removeVm())
                  .then(() => {
                    pushToast({
                      id: `vm-remove-${Date.now()}`,
                      text: tr.t('toast.vmStopped'),
                      tone: 'info',
                    });
                  })
                  .catch(handleActionError);
              }}
            >
              <span>{isRu ? 'Удалить VM' : 'Remove VM'}</span>
              <TrashIcon size={14} />
            </button>
          </AnchoredMenuPortal>
        </div>
      </div>

      {/* Workspace Download / Provisioning Error Banner */}
      {(vm.phase === 'Failed' || Boolean(vmDownloadError)) &&
      !snapshot.provisioning.active &&
      !isSetupPaused ? (
        <DownloadErrorBanner
          component="workspace"
          rawError={vmDownloadError}
          locale={snapshot.locale}
          testId="computer-vm-download-error"
          retryTestId="computer-vm-retry-btn"
          onRetry={() => {
            void runAction((b) => b.startProvisioning()).catch(handleActionError);
          }}
          secondaryAction={
            classifyDownloadError(vmDownloadError) === 'disk-space'
              ? {
                  label: isRu ? 'Перенести хранилище' : 'Change storage location',
                  testId: 'computer-vm-open-storage-btn',
                  onClick: () => {
                    void runAction((b) =>
                      b.setScreenState('screen-computer', 'running-stats'),
                    ).catch(handleActionError);
                    const el = document.querySelector('[data-testid="computer-local-storage-card"]');
                    if (el && 'scrollIntoView' in el) {
                      el.scrollIntoView({ behavior: 'smooth', block: 'center' });
                    }
                  },
                }
              : null
          }
        />
      ) : null}

      {/* Workspace Setup / Install Banner with Pause & Resume */}
      {showSetupBanner ? (
        <Card data-testid="computer-setup-banner">
          <SectionHeader
            icon={<ComputerVmIcon size={16} />}
            title={
              isSetupPaused
                ? tr.t('computer.setup.pausedStatus')
                : snapshot.plugins.activeInstall
                  ? `${snapshot.plugins.activeInstall.addonName}: ${snapshot.plugins.activeInstall.stageName} (${snapshot.plugins.activeInstall.stageIndex}/${snapshot.plugins.activeInstall.stageTotal})`
                  : snapshot.provisioning.currentLabel || formatVmPhase(vm.phase, tr)
            }
            actions={
              <div style={{ display: 'inline-flex', alignItems: 'center', gap: 8 }}>
                {isSetupPaused ? (
                  <Badge tone="warning">{tr.t('home.setup.pausedBadge')}</Badge>
                ) : null}
                {isSetupPaused ? (
                  <Button
                    size="sm"
                    variant="primary"
                    icon={<PlayIcon size={14} />}
                    data-testid="computer-setup-resume-btn"
                    onClick={() => {
                      void runAction(async (b) => {
                        const next = b.resumeWorkspaceSetup
                          ? await b.resumeWorkspaceSetup()
                          : snapshot;
                        if (next.vm.phase === 'NotProvisioned' || next.vm.phase === 'Failed') {
                          return b.startProvisioning();
                        }
                        if (next.vm.phase === 'Stopped' && !next.provisioning.active) {
                          return b.startVm();
                        }
                        const whisperAddon = next.plugins.vmAddons.find((a) => a.id === 'whisper');
                        const whisperInstalled = isComponentStrictlyInstalled(
                          whisperAddon,
                          next.dictation.whisperInstalled,
                        );
                        if (
                          next.vm.phase === 'Ready' &&
                          !whisperInstalled &&
                          !next.plugins.activeInstall
                        ) {
                          return b.installPlugin('whisper');
                        }
                        return next;
                      }).catch(handleActionError);
                    }}
                  >
                    {tr.t('computer.setup.resume')}
                  </Button>
                ) : (
                  <Button
                    size="sm"
                    variant="secondary"
                    icon={<StopSquareIcon size={14} />}
                    data-testid="computer-setup-pause-btn"
                    onClick={() => {
                      void runAction((b) =>
                        b.pauseWorkspaceSetup
                          ? b.pauseWorkspaceSetup()
                          : Promise.resolve(snapshot),
                      ).catch(handleActionError);
                    }}
                  >
                    {tr.t('computer.setup.pause')}
                  </Button>
                )}
              </div>
            }
          />
          <Meter
            value={Math.max(0, Math.min(100, setupProgressPct))}
            max={100}
            tone={isSetupPaused ? 'warning' : 'primary'}
            detail={`${Math.max(0, Math.min(100, setupProgressPct))}%`}
          />
        </Card>
      ) : null}

      {/* TAB: OVERVIEW */}
      {activeTab === 'overview' && (
        <div className="sen-screen-stack">
          {activeState === 'running-stats' && (
            <>
              <Card data-layer="UsageCard_5sPoll" data-testid="computer-telemetry-card">
                <SectionHeader
                  icon={<ActivityIcon size={16} />}
                  title={tr.t('computer.statusTitle')}
                  actions={
                    <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
                      {vm.phase !== 'Ready' ? (
                        <Badge tone={vm.phase === 'Failed' ? 'destructive' : 'neutral'}>
                          {formatVmPhase(vm.phase, tr)}
                        </Badge>
                      ) : null}
                      <Badge tone={vm.phase === 'Ready' ? 'healthy' : 'warning'} mono>
                        {tr.t('computer.telemetry.uptime')}{' '}
                        <bdi dir="ltr">{formatUptime(vm.uptimeSeconds)}</bdi>
                      </Badge>
                    </div>
                  }
                />
                <div className="sen-grid-3">
                  <Meter
                    label={`${tr.t('computer.telemetry.cpu')} (${vm.cpuCores} vCPU)`}
                    value={vm.cpuLoadPercent}
                    max={100}
                    detail={`${isRu ? 'Нагрузка' : 'Load'} ${vm.loadAverage.toFixed(2)}`}
                  />
                  <Meter
                    label={tr.t('computer.telemetry.memory')}
                    value={vm.ramUsedMb}
                    max={vm.ramMb}
                    detail={`${(vm.ramUsedMb / 1024).toFixed(1)} / ${(vm.ramMb / 1024).toFixed(1)} GiB`}
                  />
                  <Meter
                    label={tr.t('computer.telemetry.disk')}
                    value={vm.diskUsedGb}
                    max={vm.diskGb}
                    tone={vm.diskUsedGb / vm.diskGb >= 0.9 ? 'warning' : 'primary'}
                    detail={`${vm.diskUsedGb.toFixed(1)} / ${vm.diskGb} GiB`}
                  />
                </div>
              </Card>

              <Card data-testid="computer-resources-card">
                <SectionHeader
                  icon={<SlidersIcon size={16} />}
                  title={tr.t('computer.resources.title')}
                  actions={
                    vm.pendingIdleRestart ? (
                      <span style={{ fontSize: 12, color: 'var(--accent-warning)', fontWeight: 550 }}>
                        {isRu ? 'Запланирован перезапуск при простое' : 'Idle restart queued'}
                      </span>
                    ) : null
                  }
                />
                <SettingRow
                  icon={<SparkleCpuIcon size={15} />}
                  title={tr.t('computer.resources.cpuCores')}
                  description={`1–${maxCpuAllowed} ${isRu ? 'ядер' : 'cores'}`}
                  actions={
                    <Stepper
                      ariaLabel={tr.t('computer.resources.cpuCores')}
                      value={vm.cpuCores}
                      min={1}
                      max={maxCpuAllowed}
                      step={1}
                      unit="vCPU"
                      onChange={(cpuCores) => {
                        void runAction((b) => b.setVmResources({ cpuCores }))
                          .then(() => {
                            pushToast({
                              id: `vm-res-cpu-${Date.now()}`,
                              text: tr.t('toast.vmResourcesSaved'),
                              tone: 'success',
                            });
                          })
                          .catch(handleActionError);
                      }}
                    />
                  }
                />
                <SettingRow
                  icon={<ActivityIcon size={15} />}
                  title={tr.t('computer.resources.ram')}
                  description={`2,048–${maxRamAllowed.toLocaleString()} MB`}
                  actions={
                    <Stepper
                      ariaLabel={tr.t('computer.resources.ram')}
                      value={vm.ramMb}
                      min={2048}
                      max={maxRamAllowed}
                      step={512}
                      unit="MB"
                      onChange={(ramMb) => {
                        void runAction((b) => b.setVmResources({ ramMb }))
                          .then(() => {
                            pushToast({
                              id: `vm-res-ram-${Date.now()}`,
                              text: tr.t('toast.vmResourcesSaved'),
                              tone: 'success',
                            });
                          })
                          .catch(handleActionError);
                      }}
                    />
                  }
                />
                <SettingRow
                  icon={<HardDriveIcon size={15} />}
                  title={tr.t('computer.storageDiskTitle')}
                  description={tr.t('computer.storageDiskDesc')}
                  actions={
                    <div style={{ display: 'inline-flex', alignItems: 'center', gap: 8 }}>
                      <Badge mono>
                        <bdi dir="ltr">{vm.diskGb} GB</bdi>
                      </Badge>
                      <Button
                        size="sm"
                        icon={<PlusIcon size={14} />}
                        disabled={vm.diskGb >= 512}
                        data-testid="computer-disk-grow-btn"
                        onClick={() => {
                          void runAction((b) => b.setVmResources({ addDiskGb: 8 }))
                            .then(() => {
                              pushToast({
                                id: `vm-res-disk-${Date.now()}`,
                                text: tr.t('toast.vmResourcesSaved'),
                                tone: 'success',
                              });
                            })
                            .catch(handleActionError);
                        }}
                      >
                        +8 GB
                      </Button>
                      <Button
                        size="sm"
                        variant="primary"
                        icon={<RefreshIcon size={14} />}
                        onClick={() => {
                          void runAction((b) => b.restartVm())
                            .then(() => {
                              pushToast({
                                id: `vm-restart-res-${Date.now()}`,
                                text: tr.t('toast.vmRestarted'),
                                tone: 'success',
                              });
                            })
                            .catch(handleActionError);
                        }}
                      >
                        {tr.t('computer.resources.applyRestart')}
                      </Button>
                    </div>
                  }
                />
              </Card>

              <Card
                data-testid="computer-shared-folders-card"
                className={sharedDropActive ? 'sen-shared-card is-drop-active' : 'sen-shared-card'}
              >
                <SectionHeader
                  icon={<FolderIcon size={16} />}
                  title={isRu ? 'Общие папки с VM' : 'Shared Host Folders'}
                  subtitle={
                    isRu
                      ? 'Пробрасывайте папки с проектами в /home/dictator-liberated/shared/ — агент сможет читать и писать код напрямую.'
                      : 'Share local project directories into /home/dictator-liberated/shared/ so the agent can read and write code directly.'
                  }
                  actions={
                    <div style={{ display: 'inline-flex', alignItems: 'center', gap: 8 }}>
                      {sharedFolders.length > 0 ? (
                        <Badge mono>
                          {sharedFolders.length} / 16
                        </Badge>
                      ) : null}
                      <Button
                        size="sm"
                        variant="primary"
                        icon={<PlusIcon size={14} />}
                        disabled={sharedBusyId !== null}
                        data-testid="computer-shared-folder-add-btn"
                        onClick={() => {
                          void handlePickSharedFolder();
                        }}
                      >
                        {isRu ? 'Выбрать папку' : 'Add folder'}
                      </Button>
                    </div>
                  }
                />

                {sharedFoldersPendingRestart && vm.phase === 'Ready' ? (
                  <div
                    className="sen-shared-restart-banner"
                    data-testid="computer-shared-folders-restart-banner"
                  >
                    <div className="sen-shared-restart-copy">
                      <span className="sen-shared-restart-dot" aria-hidden="true" />
                      <span>
                        {isRu
                          ? 'Изменения общих папок применятся после перезапуска VM.'
                          : 'Shared folder changes will take effect after restarting the VM.'}
                      </span>
                    </div>
                    <Button
                      size="sm"
                      variant="primary"
                      icon={<RefreshIcon size={14} />}
                      data-testid="computer-shared-folders-restart-btn"
                      onClick={() => {
                        void runAction((b) => b.restartVm())
                          .then(() => {
                            pushToast({
                              id: `vm-restart-shared-${Date.now()}`,
                              text: tr.t('toast.vmRestarted'),
                              tone: 'success',
                            });
                          })
                          .catch(handleActionError);
                      }}
                    >
                      {isRu ? 'Применить и перезапустить VM' : 'Apply & restart VM'}
                    </Button>
                  </div>
                ) : null}

                {sharedFolders.length === 0 ? (
                  <button
                    type="button"
                    className={`sen-shared-dropzone${sharedDropActive ? ' is-drag-over' : ''}`}
                    data-testid="computer-shared-folders-empty"
                    disabled={sharedBusyId !== null}
                    onClick={() => {
                      void handlePickSharedFolder();
                    }}
                  >
                    <span className="sen-shared-dropzone-icon" aria-hidden="true">
                      <FolderIcon size={22} />
                    </span>
                    <span className="sen-shared-dropzone-title">
                      {sharedDropActive
                        ? isRu
                          ? 'Отпустите папку, чтобы пробросить в VM'
                          : 'Drop folder to share with VM'
                        : isRu
                          ? 'Перетащите папку с кодом сюда или нажмите, чтобы выбрать'
                          : 'Drop a project folder here or click to choose'}
                    </span>
                    <span className="sen-shared-dropzone-hint">
                      {isRu
                        ? 'Доступно внутри VM по пути /home/dictator-liberated/shared/<имя-папки>'
                        : 'Mounted inside the VM at /home/dictator-liberated/shared/<folder-name>'}
                    </span>
                  </button>
                ) : (
                  <div className="sen-shared-list" data-testid="computer-shared-folders-list">
                    {sharedFolders.map((folder) => {
                      const isRowBusy = sharedBusyId === folder.id;
                      const statusLabel = folder.mounted
                        ? isRu
                          ? 'Примонтирована'
                          : 'Mounted'
                        : folder.pendingRestart
                          ? isRu
                            ? 'Нужен перезапуск'
                            : 'Restart needed'
                          : isRu
                            ? 'Ожидает запуска VM'
                            : 'Ready on boot';
                      const statusTone = folder.mounted
                        ? 'healthy'
                        : folder.pendingRestart
                          ? 'warning'
                          : 'neutral';
                      return (
                        <div
                          key={folder.id}
                          className="sen-shared-row"
                          data-testid={`computer-shared-folder-${folder.id}`}
                        >
                          <div className="sen-shared-row-main">
                            <span className="sen-shared-row-icon" aria-hidden="true">
                              <FolderIcon size={16} />
                            </span>
                            <div className="sen-shared-row-meta">
                              <div className="sen-shared-row-title-line">
                                <span className="sen-shared-row-name">{folder.name}</span>
                                <Badge tone={statusTone}>{statusLabel}</Badge>
                              </div>
                              <div className="sen-shared-row-paths">
                                <span className="sen-shared-host-path" title={folder.hostPath}>
                                  <bdi dir="ltr">{folder.hostPath}</bdi>
                                </span>
                                <button
                                  type="button"
                                  className="sen-shared-guest-pill"
                                  title={isRu ? 'Скопировать путь в VM' : 'Copy VM path'}
                                  onClick={() => {
                                    handleCopyGuestPath(folder.guestPath);
                                  }}
                                >
                                  <span className="sen-shared-arrow" aria-hidden="true">→</span>
                                  <bdi dir="ltr">{folder.guestPath}</bdi>
                                  <CopyIcon size={12} />
                                  {copiedGuestPath === folder.guestPath ? (
                                    <span className="sen-shared-copied">✓</span>
                                  ) : null}
                                </button>
                              </div>
                            </div>
                          </div>

                          <div className="sen-shared-row-actions">
                            <div
                              className="sen-shared-mode-toggle"
                              role="group"
                              aria-label={isRu ? 'Права доступа' : 'Access mode'}
                            >
                              <button
                                type="button"
                                className={`sen-shared-mode-btn${!folder.readOnly ? ' is-active' : ''}`}
                                disabled={isRowBusy || !folder.readOnly}
                                onClick={() => {
                                  if (typeof bridge.updateVmSharedFolder !== 'function') return;
                                  setSharedBusyId(folder.id);
                                  void runAction((b) =>
                                    b.updateVmSharedFolder
                                      ? b.updateVmSharedFolder(folder.id, false)
                                      : Promise.resolve(snapshot),
                                  )
                                    .then(() => {
                                      pushToast({
                                        id: `shared-rw-${Date.now()}`,
                                        text: tr.t('toast.settingsSaved'),
                                        tone: 'success',
                                      });
                                    })
                                    .catch(handleActionError)
                                    .finally(() => {
                                      setSharedBusyId(null);
                                    });
                                }}
                              >
                                {isRu ? 'Запись' : 'RW'}
                              </button>
                              <button
                                type="button"
                                className={`sen-shared-mode-btn${folder.readOnly ? ' is-active' : ''}`}
                                disabled={isRowBusy || folder.readOnly}
                                onClick={() => {
                                  if (typeof bridge.updateVmSharedFolder !== 'function') return;
                                  setSharedBusyId(folder.id);
                                  void runAction((b) =>
                                    b.updateVmSharedFolder
                                      ? b.updateVmSharedFolder(folder.id, true)
                                      : Promise.resolve(snapshot),
                                  )
                                    .then(() => {
                                      pushToast({
                                        id: `shared-ro-${Date.now()}`,
                                        text: tr.t('toast.settingsSaved'),
                                        tone: 'success',
                                      });
                                    })
                                    .catch(handleActionError)
                                    .finally(() => {
                                      setSharedBusyId(null);
                                    });
                                }}
                              >
                                {isRu ? 'Чтение' : 'RO'}
                              </button>
                            </div>

                            <Button
                              size="sm"
                              aria-label={isRu ? 'Удалить общую папку' : 'Remove shared folder'}
                              icon={<TrashIcon size={14} />}
                              disabled={isRowBusy}
                              onClick={() => {
                                if (typeof bridge.removeVmSharedFolder !== 'function') return;
                                setSharedBusyId(folder.id);
                                void runAction((b) =>
                                  b.removeVmSharedFolder
                                    ? b.removeVmSharedFolder(folder.id)
                                    : Promise.resolve(snapshot),
                                )
                                  .then(() => {
                                    pushToast({
                                      id: `shared-rm-${Date.now()}`,
                                      text: tr.t('toast.settingsSaved'),
                                      tone: 'success',
                                    });
                                  })
                                  .catch(handleActionError)
                                  .finally(() => {
                                    setSharedBusyId(null);
                                  });
                              }}
                            />
                          </div>
                        </div>
                      );
                    })}
                    {sharedDropActive ? (
                      <div className="sen-shared-drop-inline">
                        <FolderIcon size={15} />
                        <span>
                          {isRu ? 'Отпустите папку, чтобы добавить' : 'Drop folder to add'}
                        </span>
                      </div>
                    ) : null}
                  </div>
                )}
              </Card>

              <Card data-layer="ExtraPackagesCard" data-testid="computer-packages-card">
                <SectionHeader
                  icon={<PackageIcon size={16} />}
                  title={tr.t('computer.packages.title')}
                  subtitle={tr.t('computer.packagesHint')}
                />
                <div style={{ display: 'flex', flexWrap: 'wrap', gap: 6 }}>
                  {vm.extraPackages.map((pkg) => (
                    <Badge key={pkg} mono>
                      <bdi dir="ltr">{pkg}</bdi>
                    </Badge>
                  ))}
                </div>
                <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8, alignItems: 'center' }}>
                  <SelectMenu<'apt' | 'pip'>
                    ariaLabel="Package source"
                    value={pkgSource}
                    onChange={setPkgSource}
                    options={[
                      { value: 'apt', label: tr.t('computer.packages.sourceDebian') },
                      { value: 'pip', label: tr.t('computer.packages.sourcePython') },
                    ]}
                  />
                  <div style={{ flex: '1 1 220px' }}>
                    <TextInput
                      mono
                      ariaLabel="Package names"
                      placeholder="curl, git, python3-numpy"
                      value={pkgInput}
                      onChange={setPkgInput}
                    />
                  </div>
                  <Button
                    size="sm"
                    variant="primary"
                    icon={<UpdatesDownloadIcon size={14} />}
                    disabled={!pkgInput.trim()}
                    onClick={() => {
                      void runAction((b) => b.installVmPackages(pkgSource, pkgInput.trim()))
                        .then(() => {
                          setPkgInput('');
                          pushToast({
                            id: `vm-pkg-${Date.now()}`,
                            text: tr.t('toast.settingApplied'),
                            tone: 'success',
                          });
                        })
                        .catch(handleActionError);
                    }}
                  >
                    {tr.t('computer.packages.installBtn')}
                  </Button>
                </div>
              </Card>

              {(() => {
                const isExternal = vm.storage.locationKind === 'external';
                const pathText = vm.storage.path.trim();
                const baseDesc = isExternal
                  ? isRu
                    ? 'Диск виртуального компьютера хранится во внешнем или выбранном расположении.'
                    : 'Virtual computer disk is stored in a custom or external location.'
                  : tr.t('computer.storage.localDesc');
                return (
                  <Card data-testid="computer-local-storage-card">
                    <SectionHeader
                      icon={<HardDriveIcon size={16} />}
                      title={tr.t('computer.storage.title')}
                    />
                    <SettingRow
                      icon={<FolderIcon size={15} />}
                      title={
                        isExternal
                          ? isRu
                            ? 'Внешнее хранилище активно'
                            : 'External storage active'
                          : tr.t('computer.storage.localActive')
                      }
                      description={pathText ? `${baseDesc} (${pathText})` : baseDesc}
                      actions={
                        <div style={{ display: 'inline-flex', gap: 8, flexWrap: 'wrap', alignItems: 'center' }}>
                          <div style={{ minWidth: 220 }}>
                            <TextInput
                              mono
                              dir="ltr"
                              ariaLabel={tr.t('computer.storage.changeLocation')}
                              value={migratePath}
                              onChange={setMigratePath}
                            />
                          </div>
                          {typeof bridge.pickVmSharedFolder === 'function' ? (
                            <Button
                              size="sm"
                              icon={<FolderIcon size={14} />}
                              data-testid="computer-storage-browse-btn"
                              onClick={() => {
                                void bridge
                                  .pickVmSharedFolder?.()
                                  .then((picked) => {
                                    if (picked) {
                                      setMigratePath(picked);
                                    }
                                  })
                                  .catch(handleActionError);
                              }}
                            >
                              {tr.t('computer.storage.browseBtn')}
                            </Button>
                          ) : null}
                          <Button
                            size="sm"
                            variant="primary"
                            icon={<HardDriveIcon size={14} />}
                            disabled={!migratePath.trim()}
                            onClick={() => {
                              void runAction((b) => b.migrateVmStorage(migratePath.trim()))
                                .then(() => {
                                  pushToast({
                                    id: `vm-migrate-${Date.now()}`,
                                    text: tr.t('toast.settingsSaved'),
                                    tone: 'success',
                                  });
                                })
                                .catch(handleActionError);
                            }}
                          >
                            {tr.t('computer.storage.changeLocation')}
                          </Button>
                          {isExternal ? (
                            <Button
                              size="sm"
                              icon={<RefreshIcon size={14} />}
                              data-testid="computer-storage-revert-local-btn"
                              onClick={() => {
                                void runAction((b) => b.revertLocalStorage())
                                  .then(() => {
                                    pushToast({
                                      id: `vm-revert-${Date.now()}`,
                                      text: tr.t('toast.settingsSaved'),
                                      tone: 'success',
                                    });
                                  })
                                  .catch(handleActionError);
                              }}
                            >
                              {tr.t('computer.storage.revertLocalShort')}
                            </Button>
                          ) : null}
                        </div>
                      }
                    />
                  </Card>
                );
              })()}

              <Card id="target-snapshot-card" data-layer="SavedDisksCard" data-testid="computer-snapshots-card">
                <SectionHeader
                  icon={<HistoryIcon size={16} />}
                  title={tr.t('computer.snapshots.title')}
                  actions={
                    <div style={{ display: 'inline-flex', gap: 8, alignItems: 'center' }}>
                      <Badge mono>
                        <bdi dir="ltr">{vm.preResetSnapshots.length}</bdi>
                      </Badge>
                      <Button
                        size="sm"
                        icon={<PlusIcon size={14} />}
                        onClick={() => {
                          void runAction((b) => b.resetVmDisk())
                            .then(() => {
                              pushToast({
                                id: `vm-rotate-${Date.now()}`,
                                text: tr.t('toast.settingsSaved'),
                                tone: 'success',
                              });
                            })
                            .catch(handleActionError);
                        }}
                      >
                        {tr.t('computer.storage.rotateResetCopy')}
                      </Button>
                    </div>
                  }
                />
                {vm.preResetSnapshots.length === 0 ? (
                  <div className="sen-empty-well">
                    {isRu ? 'Сохранённых копий диска пока нет.' : 'No saved disk copies yet.'}
                  </div>
                ) : (
                  vm.preResetSnapshots.slice(0, 3).map((snap) => (
                    <SettingRow
                      key={snap.slotId}
                      icon={<HistoryIcon size={15} />}
                      title={snap.label}
                      description={`${snap.createdIso} · ${(snap.sizeBytes / 1_073_741_824).toFixed(1)} GiB`}
                      actions={
                        <div style={{ display: 'inline-flex', gap: 6 }}>
                          <Button
                            size="sm"
                            variant="primary"
                            icon={<HistoryIcon size={14} />}
                            onClick={() => {
                              void runAction((b) => b.restorePreResetCopy(snap.slotId))
                                .then(() => {
                                  pushToast({
                                    id: `vm-snap-restore-${Date.now()}`,
                                    text: tr.t('toast.settingsSaved'),
                                    tone: 'success',
                                  });
                                })
                                .catch(handleActionError);
                            }}
                          >
                            {tr.t('computer.snapshots.restore')}
                          </Button>
                          <Button
                            size="sm"
                            icon={<TrashIcon size={14} />}
                            onClick={() => {
                              void runAction((b) => b.deletePreResetCopy(snap.slotId))
                                .then(() => {
                                  pushToast({
                                    id: `vm-snap-del-${Date.now()}`,
                                    text: tr.t('toast.settingsSaved'),
                                    tone: 'success',
                                  });
                                })
                                .catch(handleActionError);
                            }}
                          >
                            {tr.t('common.remove')}
                          </Button>
                        </div>
                      }
                    />
                  ))
                )}
              </Card>
            </>
          )}

          {activeState === 'local-storage' && (() => {
            const isExternal = vm.storage.locationKind === 'external';
            const pathText = vm.storage.path.trim();
            const baseDesc = isExternal
              ? isRu
                ? 'Диск виртуального компьютера хранится во внешнем или выбранном расположении.'
                : 'Virtual computer disk is stored in a custom or external location.'
              : tr.t('computer.storage.localDesc');
            return (
              <Card data-testid="computer-local-storage-card">
                <SectionHeader
                  icon={<HardDriveIcon size={16} />}
                  title={tr.t('computer.storage.title')}
                />
                <SettingRow
                  icon={<FolderIcon size={15} />}
                  title={
                    isExternal
                      ? isRu
                        ? 'Внешнее хранилище активно'
                        : 'External storage active'
                      : tr.t('computer.storage.localActive')
                  }
                  description={pathText ? `${baseDesc} (${pathText})` : baseDesc}
                  actions={
                    <div style={{ display: 'inline-flex', gap: 8, flexWrap: 'wrap', alignItems: 'center' }}>
                      <div style={{ minWidth: 220 }}>
                        <TextInput
                          mono
                          dir="ltr"
                          ariaLabel={tr.t('computer.storage.changeLocation')}
                          value={migratePath}
                          onChange={setMigratePath}
                        />
                      </div>
                      {typeof bridge.pickVmSharedFolder === 'function' ? (
                        <Button
                          size="sm"
                          icon={<FolderIcon size={14} />}
                          data-testid="computer-storage-browse-btn"
                          onClick={() => {
                            void bridge
                              .pickVmSharedFolder?.()
                              .then((picked) => {
                                if (picked) {
                                  setMigratePath(picked);
                                }
                              })
                              .catch(handleActionError);
                          }}
                        >
                          {tr.t('computer.storage.browseBtn')}
                        </Button>
                      ) : null}
                      <Button
                        size="sm"
                        variant="primary"
                        icon={<HardDriveIcon size={14} />}
                        disabled={!migratePath.trim()}
                        onClick={() => {
                          void runAction((b) => b.migrateVmStorage(migratePath.trim()))
                            .then(() => {
                              pushToast({
                                id: `vm-migrate-loc-${Date.now()}`,
                                text: tr.t('toast.settingsSaved'),
                                tone: 'success',
                              });
                            })
                            .catch(handleActionError);
                        }}
                      >
                        {tr.t('computer.storage.changeLocation')}
                      </Button>
                      {isExternal ? (
                        <Button
                          size="sm"
                          icon={<RefreshIcon size={14} />}
                          data-testid="computer-storage-revert-local-btn"
                          onClick={() => {
                            void runAction((b) => b.revertLocalStorage())
                              .then(() => {
                                pushToast({
                                  id: `vm-revert-loc-${Date.now()}`,
                                  text: tr.t('toast.settingsSaved'),
                                  tone: 'success',
                                });
                              })
                              .catch(handleActionError);
                          }}
                        >
                          {tr.t('computer.storage.revertLocalShort')}
                        </Button>
                      ) : null}
                    </div>
                  }
                />
              </Card>
            );
          })()}

          {activeState === 'external-migration' && (
            <div className="sen-screen-stack">
              <Card data-layer="ExternalMigrationProgress">
                <SectionHeader
                  icon={<HardDriveIcon size={16} />}
                  title={tr.t('computer.storage.movingTitle')}
                  subtitle={tr.t('computer.storage.movingDesc')}
                />
                <Meter
                  value={Math.round(vm.storage.progressPercent)}
                  max={100}
                  detail={`${Math.round(vm.storage.progressPercent)}%`}
                />
              </Card>

              <Card variant="alert" data-layer="MissingDriveError" data-testid="computer-unmounted-drive-card">
                <SectionHeader
                  icon={<WarningTriangleIcon size={16} />}
                  title={tr.t('computer.storage.unmountedTitle')}
                  subtitle={tr.t('computer.storage.unmountedDesc')}
                  actions={
                    <Button
                      size="sm"
                      variant="primary"
                      icon={<HistoryIcon size={14} />}
                      onClick={() => {
                        void runAction((b) => b.revertLocalStorage())
                          .then(() => {
                            pushToast({
                              id: `vm-revert-unm-${Date.now()}`,
                              text: tr.t('toast.settingsSaved'),
                              tone: 'success',
                            });
                          })
                          .catch(handleActionError);
                      }}
                    >
                      {tr.t('computer.storage.revertLocal')}
                    </Button>
                  }
                />
              </Card>
            </div>
          )}

          {activeState === 'snapshot-reset' && (
            <Card id="target-snapshot-card" data-layer="SavedDisksCard" data-testid="computer-snapshots-card">
              <SectionHeader
                icon={<HistoryIcon size={16} />}
                title={tr.t('computer.snapshots.title')}
                actions={
                  <div style={{ display: 'inline-flex', gap: 8, alignItems: 'center' }}>
                    <Badge mono>
                      <bdi dir="ltr">{vm.preResetSnapshots.length}</bdi>
                    </Badge>
                    <Button
                      size="sm"
                      icon={<PlusIcon size={14} />}
                      onClick={() => {
                        void runAction((b) => b.resetVmDisk())
                          .then(() => {
                            pushToast({
                              id: `vm-rotate-s-${Date.now()}`,
                              text: tr.t('toast.settingsSaved'),
                              tone: 'success',
                            });
                          })
                          .catch(handleActionError);
                      }}
                    >
                      {tr.t('computer.storage.rotateResetCopy')}
                    </Button>
                  </div>
                }
              />
              {vm.preResetSnapshots.slice(0, 3).map((snap) => (
                <SettingRow
                  key={snap.slotId}
                  icon={<HistoryIcon size={15} />}
                  title={snap.label}
                  description={`${snap.createdIso} · ${(snap.sizeBytes / 1_073_741_824).toFixed(1)} GiB`}
                  actions={
                    <div style={{ display: 'inline-flex', gap: 6 }}>
                      <Button
                        size="sm"
                        variant="primary"
                        icon={<HistoryIcon size={14} />}
                        onClick={() => {
                          void runAction((b) => b.restorePreResetCopy(snap.slotId))
                            .then(() => {
                              pushToast({
                                id: `vm-snap-restore-s-${Date.now()}`,
                                text: tr.t('toast.settingsSaved'),
                                tone: 'success',
                              });
                            })
                            .catch(handleActionError);
                        }}
                      >
                        {tr.t('computer.snapshots.restore')}
                      </Button>
                      <Button
                        size="sm"
                        icon={<TrashIcon size={14} />}
                        onClick={() => {
                          void runAction((b) => b.deletePreResetCopy(snap.slotId))
                            .then(() => {
                              pushToast({
                                id: `vm-snap-del-s-${Date.now()}`,
                                text: tr.t('toast.settingsSaved'),
                                tone: 'success',
                              });
                            })
                            .catch(handleActionError);
                        }}
                      >
                        {tr.t('common.remove')}
                      </Button>
                    </div>
                  }
                />
              ))}
            </Card>
          )}
        </div>
      )}

      {/* TAB: DESKTOP (Live VNC Viewport + Interactive VM TTY + Diagnostic Console) */}
      {activeTab === 'desktop' && (
        <div className="sen-screen-stack">
          {isDesktopInstalled &&
            (activeState === 'takeover-active' || activeState === 'passive-thumbnail') && (
              <Card
                data-layer="DesktopVncViewportCard"
                data-testid="computer-desktop-viewport-card"
              >
                <SectionHeader
                  icon={<ComputerVmIcon size={16} />}
                  title={
                    vm.desktopTakeoverActive
                      ? tr.t('computer.desktop.takeoverTitle')
                      : tr.t('computer.desktop.passiveTitle')
                  }
                  subtitle={tr.t('computer.desktop.releaseHint')}
                  actions={
                    <div
                      style={{
                        display: 'inline-flex',
                        alignItems: 'center',
                        gap: 6,
                        flexWrap: 'wrap',
                      }}
                    >
                      <Badge tone={vm.desktopTakeoverActive ? 'primary' : 'neutral'} mono>
                        {vm.desktopTakeoverActive
                          ? tr.t('computer.desktop.activeControl')
                          : tr.t('computer.desktop.viewOnly')}
                      </Badge>
                      <Button
                        size="sm"
                        variant={vm.desktopTakeoverActive ? 'secondary' : 'primary'}
                        data-testid="computer-desktop-takeover-btn"
                        onClick={() => {
                          void runAction((b) =>
                            b.setDesktopTakeover(!vm.desktopTakeoverActive),
                          ).catch(handleActionError);
                        }}
                      >
                        {vm.desktopTakeoverActive
                          ? tr.t('computer.desktop.releaseChord')
                          : tr.t('computer.desktop.engageTakeover')}
                      </Button>
                      <Button
                        size="sm"
                        data-testid="computer-desktop-detach-btn"
                        onClick={() => {
                          void runAction((b) => b.openDetachedDesktop()).catch(handleActionError);
                        }}
                      >
                        {vm.desktopDetachedOpen
                          ? tr.t('computer.desktop.focusDetached')
                          : tr.t('computer.desktop.detachWindow')}
                      </Button>
                    </div>
                  }
                />
                <div
                  className={[
                    'sen-vm-viewport',
                    vm.desktopTakeoverActive ? 'is-takeover' : '',
                  ]
                    .filter(Boolean)
                    .join(' ')}
                >
                  <VmVncViewport
                    testId="computer-desktop-canvas"
                    className="sen-vnc-canvas"
                    ariaLabel={
                      vm.desktopTakeoverActive
                        ? tr.t('computer.desktop.takeoverTitle')
                        : tr.t('computer.desktop.passiveTitle')
                    }
                    wsUrl={desktopWsBridgeUrl}
                    vmPhase={vm.phase}
                    takeoverActive={vm.desktopTakeoverActive}
                    onEngageTakeover={() => {
                      if (!vm.desktopTakeoverActive) {
                        void runAction((b) => b.setDesktopTakeover(true)).catch(handleActionError);
                      }
                    }}
                    onReleaseTakeover={() => {
                      if (vm.desktopTakeoverActive) {
                        void runAction((b) => b.setDesktopTakeover(false)).catch(handleActionError);
                      }
                    }}
                  />
                  {(vm.phase === 'Stopped' || vm.phase === 'NotProvisioned') && (
                    <div
                      style={{
                        display: 'flex',
                        alignItems: 'center',
                        justifyContent: 'space-between',
                        gap: 10,
                        flexWrap: 'wrap',
                      }}
                    >
                      <span>{tr.t('computer.desktop.unavailableTitle')}</span>
                      <Button
                        size="sm"
                        variant="primary"
                        onClick={() => {
                          void runAction((b) => b.startVm())
                            .then(() => {
                              pushToast({
                                id: `vm-start-desk-${Date.now()}`,
                                text: tr.t('toast.vmStarted'),
                                tone: 'success',
                              });
                            })
                            .catch(handleActionError);
                        }}
                      >
                        {tr.t('computer.desktop.startRestartVm')}
                      </Button>
                    </div>
                  )}
                </div>
              </Card>
            )}

          {/* Interactive VM TTY as user `dictator-liberated` */}
          <Card data-layer="VmDictatorLiberatedTtyCard" data-testid="computer-tty-card">
            <SectionHeader
              icon={<TerminalIcon size={16} />}
              title={tr.t('computer.tty.title')}
              subtitle={tr.t('computer.tty.subtitle')}
              actions={
                <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
                  <Badge tone={vm.phase === 'Ready' ? 'healthy' : 'neutral'} mono>
                    {tr.t('computer.tty.userBadge')}
                  </Badge>
                  <Button
                    size="sm"
                    icon={<CopyIcon size={13} />}
                    disabled={ttyEntries.length === 0}
                    onClick={() => {
                      const transcript = ttyEntries
                        .map((e) =>
                          [`${e.prompt} ${e.command}`, e.stdout.trimEnd(), e.stderr.trimEnd()]
                            .filter(Boolean)
                            .join('\n'),
                        )
                        .join('\n');
                      if (
                        transcript &&
                        typeof navigator !== 'undefined' &&
                        typeof navigator.clipboard.writeText === 'function'
                      ) {
                        void navigator.clipboard.writeText(transcript).catch(() => undefined);
                      }
                      pushToast({
                        id: `tty-copy-${Date.now()}`,
                        tone: 'info',
                        text: tr.t('common.copied'),
                      });
                    }}
                  >
                    {tr.t('computer.tty.copyBtn')}
                  </Button>
                  <Button
                    size="sm"
                    data-testid="computer-tty-clear-btn"
                    onClick={() => {
                      setTtyEntries([]);
                    }}
                  >
                    {tr.t('computer.tty.clearBtn')}
                  </Button>
                  <Button
                    size="sm"
                    icon={<RefreshIcon size={13} />}
                    data-testid="computer-tty-reset-btn"
                    onClick={() => {
                      void handleTtyReset();
                    }}
                  >
                    {tr.t('computer.tty.resetBtn')}
                  </Button>
                </div>
              }
            />

            <div className="sen-vm-tty">
              <div className="sen-vm-tty-header">
                <span className="sen-vm-tty-prompt-badge">
                  <bdi dir="ltr">{formatTtyPrompt(ttyUser, ttyCwd)}</bdi>
                </span>
              </div>

              <div
                ref={ttyOutputRef}
                className="sen-vm-tty-output"
                data-testid="computer-tty-output"
                dir="ltr"
                onClick={() => {
                  const sel = typeof window !== 'undefined' ? window.getSelection()?.toString() : '';
                  if (!sel) {
                    ttyInputRef.current?.focus();
                  }
                }}
              >
                {vm.phase !== 'Ready' && ttyEntries.length === 0 ? (
                  <div className="sen-vm-tty-stopped">{tr.t('computer.tty.stoppedHint')}</div>
                ) : ttyEntries.length === 0 ? null : (
                  ttyEntries.map((entry) => (
                    <div key={entry.id} className="sen-vm-tty-entry">
                      <div className="sen-vm-tty-cmd-line">
                        <span className="sen-vm-tty-prompt">{entry.prompt}</span> {entry.command}
                      </div>
                      {entry.stdout ? <pre className="sen-vm-tty-stdout">{entry.stdout}</pre> : null}
                      {entry.stderr ? <pre className="sen-vm-tty-stderr">{entry.stderr}</pre> : null}
                    </div>
                  ))
                )}
              </div>

              <div className="sen-vm-tty-input-row" dir="ltr">
                <label className="sen-vm-tty-input-box">
                  <span className="sen-vm-tty-prompt">{formatTtyPrompt(ttyUser, ttyCwd)}</span>
                  <input
                    ref={ttyInputRef}
                    type="text"
                    className="sen-vm-tty-input"
                    aria-label={tr.t('computer.tty.title')}
                    data-testid="computer-tty-input"
                    placeholder={isRu ? 'Введите команду…' : 'Type a command…'}
                    disabled={vm.phase !== 'Ready' || ttyBusy}
                    value={ttyInput}
                    onChange={(e) => {
                      setTtyInput(e.target.value);
                    }}
                    onKeyDown={handleTtyKeyDown}
                  />
                </label>
                <Button
                  size="sm"
                  variant="primary"
                  icon={<PlayIcon size={13} />}
                  data-testid="computer-tty-send-btn"
                  disabled={vm.phase !== 'Ready' || ttyBusy || !ttyInput.trim()}
                  onClick={() => {
                    void handleTtyRun();
                  }}
                >
                  {tr.t('computer.tty.sendBtn')}
                </Button>
              </div>
            </div>
          </Card>

          {(!isDesktopInstalled || activeState === 'desktop-not-installed') && (
            <Card data-layer="DesktopNotInstalledCard" data-testid="computer-desktop-not-installed">
              <SectionHeader
                icon={<ComputerVmIcon size={16} />}
                title={tr.t('computer.desktop.notInstalledTitle')}
                actions={
                  !desktopInstall && desktopAddon?.backoffNote ? (
                    <Badge tone="destructive" data-testid="computer-desktop-failed-badge">
                      {isRu ? 'Не скачалось' : 'Download failed'}
                    </Badge>
                  ) : (
                    <Button
                      size="sm"
                      variant="primary"
                      icon={<UpdatesDownloadIcon size={14} />}
                      data-testid="computer-desktop-install-btn"
                      disabled={Boolean(desktopInstall)}
                      onClick={() => {
                        void runAction((b) => b.installPlugin('desktop')).catch(handleActionError);
                      }}
                    >
                      {desktopInstall
                        ? `${isRu ? 'Установка' : 'Installing'} ${Math.round(desktopInstall.progressPercent)}%`
                        : tr.t('computer.desktop.installBtn')}
                    </Button>
                  )
                }
              />
              {!desktopInstall && desktopAddon?.backoffNote ? (
                <DownloadErrorBanner
                  compact
                  component="desktop"
                  rawError={desktopAddon.backoffNote}
                  attemptCount={desktopAddon.failureAttempts}
                  locale={snapshot.locale}
                  testId="computer-desktop-download-error"
                  retryTestId="computer-desktop-install-btn"
                  onRetry={() => {
                    void runAction((b) => b.retryFailedPlugin('desktop')).catch(handleActionError);
                  }}
                />
              ) : null}
              {desktopInstall ? (
                <div
                  className="sen-desktop-install-progress"
                  data-testid="computer-desktop-install-progress"
                >
                  <div className="sen-desktop-install-progress-header">
                    <span className="sen-desktop-install-stage">
                      {`${desktopInstall.addonName}: ${desktopInstall.stageName} (${desktopInstall.stageIndex}/${desktopInstall.stageTotal})`}
                    </span>
                    <span className="sen-desktop-install-pct">
                      <bdi dir="ltr">
                        {Math.max(0, Math.min(100, Math.round(desktopInstall.progressPercent)))}%
                      </bdi>
                    </span>
                  </div>
                  <div
                    className="sen-desktop-install-bar-track"
                    role="progressbar"
                    aria-valuenow={Math.max(0, Math.min(100, Math.round(desktopInstall.progressPercent)))}
                    aria-valuemin={0}
                    aria-valuemax={100}
                    aria-label={desktopInstall.stageName}
                  >
                    <div
                      className="sen-desktop-install-bar-fill"
                      style={{
                        width: `${Math.max(0, Math.min(100, Math.round(desktopInstall.progressPercent)))}%`,
                      }}
                    />
                  </div>
                  {desktopInstall.logLines.length > 0 ? (
                    <div
                      className="sen-desktop-install-logs"
                      data-testid="computer-desktop-install-logs"
                    >
                      {desktopInstall.logLines.slice(-4).map((line, idx) => (
                        <div key={`${idx}-${line.slice(0, 24)}`} className="sen-desktop-install-log-line">
                          <bdi dir="ltr">{line}</bdi>
                        </div>
                      ))}
                    </div>
                  ) : null}
                </div>
              ) : null}
              <SettingRow
                icon={<ComputerVmIcon size={15} />}
                title={tr.t('computer.desktop.feature1Title')}
                description={tr.t('computer.desktop.feature1Desc')}
              />
              <SettingRow
                icon={<ActivityIcon size={15} />}
                title={tr.t('computer.desktop.feature2Title')}
                description={tr.t('computer.desktop.feature2Desc')}
              />
              <SettingRow
                icon={<SlidersIcon size={15} />}
                title={tr.t('computer.desktop.feature3Title')}
                description={tr.t('computer.desktop.feature3Desc')}
              />
            </Card>
          )}

          {(activeState === 'takeover-active' || activeState === 'passive-thumbnail') && (
            <Card data-layer="ConsoleTakeoverCard" data-testid="computer-console-card">
              <SectionHeader
                icon={<TerminalIcon size={15} />}
                title={tr.t('computer.console.title')}
                actions={
                  <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
                    <Button
                      size="sm"
                      disabled={displayedConsoleLines.length === 0}
                      onClick={() => {
                        if (
                          typeof navigator !== 'undefined' &&
                          typeof navigator.clipboard.writeText === 'function'
                        ) {
                          void navigator.clipboard
                            .writeText(displayedConsoleLines.join('\n'))
                            .catch(() => undefined);
                        }
                        pushToast({
                          id: `console-copy-${Date.now()}`,
                          tone: 'info',
                          text: tr.t('computer.desktop.copiedLogs'),
                        });
                      }}
                    >
                      {tr.t('computer.desktop.copyLogs')}
                    </Button>
                    <Button
                      size="sm"
                      icon={<TrashIcon size={14} />}
                      onClick={() => {
                        setConsoleCleared(true);
                      }}
                    >
                      {tr.t('computer.console.clearOutput')}
                    </Button>
                  </div>
                }
              />
              <div style={{ display: 'flex', flexWrap: 'wrap', gap: 6 }}>
                {[
                  'uname -a',
                  'df -h',
                  'systemctl status dictator-liberated-hermes-agent dictator-liberated-hermes-gateway',
                  'free -m',
                ].map((cmd) => (
                  <Button
                    key={cmd}
                    size="sm"
                    onClick={() => {
                      setConsoleCleared(false);
                      void runAction((b) => b.execVmConsole(cmd)).catch(handleActionError);
                    }}
                  >
                    <bdi dir="ltr">{cmd}</bdi>
                  </Button>
                ))}
              </div>
              <div className="sen-log-box" data-testid="computer-console-output">
                <bdi dir="ltr">
                  {displayedConsoleLines.join('\n') || tr.t('computer.desktop.consoleCleared')}
                </bdi>
              </div>
              <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8 }}>
                <div style={{ flex: '1 1 220px' }}>
                  <TextInput
                    mono
                    dir="ltr"
                    ariaLabel="Guest diagnostic command"
                    placeholder={tr.t('computer.console.placeholder')}
                    value={consoleCmd}
                    onChange={setConsoleCmd}
                  />
                </div>
                <Button
                  size="sm"
                  variant="primary"
                  icon={<PlayIcon size={14} />}
                  disabled={!consoleCmd.trim()}
                  onClick={() => {
                    setConsoleCleared(false);
                    void runAction((b) => b.execVmConsole(consoleCmd.trim()))
                      .then(() => {
                        setConsoleCmd('');
                      })
                      .catch(handleActionError);
                  }}
                >
                  {tr.t('computer.console.execute')}
                </Button>
              </div>
            </Card>
          )}
        </div>
      )}

      {/* TAB: ACTIVITY */}
      {activeTab === 'activity' && (
        <Card data-layer="ComputerActivityTab" data-testid="computer-activity-card">
          <SectionHeader
            icon={<ActivityIcon size={16} />}
            title={tr.t('computer.activity.title')}
            actions={
              <div style={{ display: 'inline-flex', flexWrap: 'wrap', gap: 6 }}>
                <Button
                  size="sm"
                  icon={<CopyIcon size={13} />}
                  onClick={() => {
                    const clip = navigator.clipboard as Clipboard | undefined;
                    if (clip) {
                      void clip.writeText(filteredActivity.join('\n')).catch(() => undefined);
                    }
                    pushToast({
                      id: `copy-act-log-${Date.now()}`,
                      text: tr.t('computer.desktop.copiedLogs'),
                      tone: 'success',
                    });
                  }}
                >
                  {tr.t('common.copy')}
                </Button>
                <Button
                  size="sm"
                  icon={<FolderIcon size={13} />}
                  onClick={() => {
                    void bridge.revealInFileManager(vm.storage.path).catch(handleActionError);
                  }}
                >
                  {tr.t('computer.activity.revealFileManager')}
                </Button>
                <Button
                  size="sm"
                  variant="primary"
                  icon={<UpdatesDownloadIcon size={14} />}
                  onClick={() => {
                    void runAction((b) => b.exportDiagnosticsBundle())
                      .then(() => {
                        pushToast({
                          id: `diag-export-${Date.now()}`,
                          text: tr.t('toast.diagnosticsExported'),
                          tone: 'success',
                        });
                      })
                      .catch(handleActionError);
                  }}
                >
                  {tr.t('computer.activity.exportBundle')}
                </Button>
              </div>
            }
          />
          <TextInput
            type="search"
            ariaLabel={tr.t('computer.activity.filterPlaceholder')}
            placeholder={tr.t('computer.activity.filterPlaceholder')}
            value={activityFilter}
            onChange={setActivityFilter}
          />
          <div className="sen-log-box" data-testid="computer-activity-log-box">
            <bdi dir="ltr">{filteredActivity.join('\n')}</bdi>
          </div>
        </Card>
      )}
    </div>
  );
}
