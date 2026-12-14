import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { createTranslator, getDirection } from '@dictator-liberated/i18n';
import {
  SCREEN_STATE_INVENTORY,
  useBridge,
  type DesktopSettings,
  type DictationShortcutStatus,
  type GraphicsAccelerationMode,
  type HomeStateId,
  type OverlayTransparencyMode,
  type VmPhase,
} from '../../bridge';
import {
  ActivityIcon,
  AnchoredMenuPortal,
  Badge,
  Button,
  Card,
  CheckIcon,
  ChevronDownIcon,
  ChevronRightIcon,
  CloseXIcon,
  ComputerVmIcon,
  CopyIcon,
  DownloadErrorBanner,
  HomeNavIcon,
  HostDesktopIcon,
  InfoCircleIcon,
  LinkIcon,
  Meter,
  ModalSheet,
  MoreHorizontalIcon,
  PlayIcon,
  ProviderIcon,
  RefreshIcon,
  SectionHeader,
  SegmentedControl,
  SettingRow,
  SlidersIcon,
  SparkleCpuIcon,
  SparkleIcon,
  StopSquareIcon,
  Switch,
  TerminalIcon,
  TipViewer,
  UpdatesDownloadIcon,
  getAuthStatusCopy,
  resolveAuthProviderIcon,
  WrenchIcon,
  type CapabilityTip,
} from '../../components/ui';
import { AiParticleOrb, type ParticleOrbMode } from './AiParticleOrb';
import {
  extractWorkspaceErrorFromSnapshot,
  isComponentStrictlyInstalled,
  resolveComponentKindFromAddonId,
} from '../../utils/downloadErrors';
import '../s01_s08_styles.css';

const VM_9_STEP_KEYS = [
  'home.vmStep.download',
  'home.vmStep.unpack',
  'home.vmStep.boot',
  'home.vmStep.agent',
  'home.vmStep.tools',
  'home.vmStep.toolbox',
  'home.vmStep.memory',
  'home.vmStep.warmup',
  'home.vmStep.start',
] as const;

function resolveHomeStateLabel(state: HomeStateId): string {
  switch (state) {
    case 'fresh':
      return 'Fresh';
    case 'step1-ai':
      return 'Step 1: AI';
    case 'step2-pairing':
      return 'Step 2: Pairing';
    case 'step3-ready':
      return 'Step 3: Ready';
    case 'error-recovery':
      return 'Error & Recovery';
  }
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

export interface HomeSetupScreenProps {
  readonly debugStates?: boolean;
}

export function HomeSetupScreen({ debugStates }: HomeSetupScreenProps = {}) {
  const { bridge, snapshot, runAction, pushToast } = useBridge();
  const tr = useMemo(() => createTranslator(snapshot.locale), [snapshot.locale]);
  const dir = getDirection(snapshot.locale);
  const isRu = snapshot.locale === 'ru';
  const showDebugBar = isDebugEnabled(debugStates);

  const activeState = snapshot.activeStates['screen-home'];
  const [overflowOpen, setOverflowOpen] = useState(false);
  const overflowBtnRef = useRef<HTMLButtonElement | null>(null);
  const [tipsModalOpen, setTipsModalOpen] = useState(false);
  const [stepsExpanded, setStepsExpanded] = useState(snapshot.provisioning.active);
  const [dismissedIncidents, setDismissedIncidents] = useState<string[]>([]);
  const [vmActionPending, setVmActionPending] = useState<'starting' | 'stopping' | null>(null);
  const [shortcutStatus, setShortcutStatus] = useState<DictationShortcutStatus | null>(null);

  useEffect(() => {
    let mounted = true;
    if (bridge.getDictationShortcutStatus) {
      void bridge
        .getDictationShortcutStatus()
        .then((status) => {
          if (mounted) {
            setShortcutStatus(status);
          }
        })
        .catch(() => undefined);
    }
    return () => {
      mounted = false;
    };
  }, [bridge]);

  const desktopSettings: DesktopSettings = snapshot.desktopSettings ?? {
    hudOverlayEnabled: true,
    confirmOverlayEnabled: true,
    replyToastEnabled: true,
    trayPopoverEnabled: true,
    overlayTransparency: 'auto',
    overlaysAlwaysOnTop: true,
    graphicsAcceleration: 'auto',
    minimizeToTray: true,
    launchAtLogin: snapshot.presence.launchAtLogin,
  };

  const updateDesktopSettings = useCallback(
    (patch: Partial<DesktopSettings>) => {
      void runAction((b) =>
        b.setDesktopSettings
          ? b.setDesktopSettings(patch)
          : patch.launchAtLogin !== undefined
            ? b.setPresencePrefs({ launchAtLogin: patch.launchAtLogin })
            : b.getSnapshot(),
      )
        .then(() => {
          const isGraphicsChange = patch.graphicsAcceleration !== undefined;
          pushToast({
            id: `home-desktop-ok-${Date.now()}`,
            text: isGraphicsChange ? tr.t('toast.restartRequired') : tr.t('toast.settingsSaved'),
            tone: isGraphicsChange ? 'info' : 'success',
          });
        })
        .catch((err: unknown) => {
          pushToast({
            id: `home-desktop-err-${Date.now()}`,
            text: err instanceof Error ? err.message : String(err),
            tone: 'error',
          });
        });
    },
    [pushToast, runAction, tr],
  );

  const safeRunAction = useCallback(
    (fn: Parameters<typeof runAction>[0]) => {
      return runAction(fn).catch((err: unknown) => {
        pushToast({
          id: `home-err-${Date.now()}`,
          text: err instanceof Error ? err.message : String(err),
          tone: 'error',
        });
        return null;
      });
    },
    [pushToast, runAction],
  );

  const handleStartVm = useCallback(() => {
    setVmActionPending('starting');
    void safeRunAction((b) => b.startVm())
      .then((res) => {
        if (res) {
          pushToast({
            id: `home-vm-start-${Date.now()}`,
            text: tr.t('toast.vmStarted'),
            tone: 'success',
          });
        }
      })
      .finally(() => {
        setVmActionPending(null);
      });
  }, [pushToast, safeRunAction, tr]);

  const handleStopVm = useCallback(() => {
    setVmActionPending('stopping');
    void safeRunAction((b) => b.stopVm())
      .then((res) => {
        if (res) {
          pushToast({
            id: `home-vm-stop-${Date.now()}`,
            text: tr.t('toast.vmStopped'),
            tone: 'info',
          });
        }
      })
      .finally(() => {
        setVmActionPending(null);
      });
  }, [pushToast, safeRunAction, tr]);

  const handleRestartVm = useCallback(() => {
    setVmActionPending('starting');
    void safeRunAction((b) => b.restartVm())
      .then((res) => {
        if (res) {
          pushToast({
            id: `home-vm-restart-${Date.now()}`,
            text: tr.t('toast.vmRestarted'),
            tone: 'success',
          });
        }
      })
      .finally(() => {
        setVmActionPending(null);
      });
  }, [pushToast, safeRunAction, tr]);

  const isModelConfigured = Boolean(snapshot.models.activeProviderId);
  const isVmReady = snapshot.vm.phase === 'Ready';
  const isSetupPaused = Boolean(snapshot.provisioning.paused);
  const isSetupActive =
    !isSetupPaused &&
    (snapshot.provisioning.active ||
      snapshot.vm.phase === 'Provisioning' ||
      snapshot.vm.phase === 'Starting' ||
      snapshot.vm.phase === 'InstallingPlugin' ||
      snapshot.plugins.activeInstall !== null);
  const vmDownloadError = extractWorkspaceErrorFromSnapshot(snapshot);
  const failedAddons = useMemo(
    () =>
      snapshot.plugins.vmAddons.filter(
        (a) =>
          !isComponentStrictlyInstalled(a, a.installed) &&
          snapshot.plugins.activeInstall?.addonId !== a.id &&
          Boolean(a.backoffNote && a.backoffNote.trim().length > 0),
      ),
    [snapshot.plugins.vmAddons, snapshot.plugins.activeInstall?.addonId],
  );
  const showSetupJourneyCard =
    activeState === 'fresh' || activeState === 'step1-ai' || activeState === 'step2-pairing';

  const handlePauseSetup = useCallback(() => {
    void safeRunAction((b) =>
      b.pauseWorkspaceSetup ? b.pauseWorkspaceSetup() : Promise.resolve(snapshot),
    );
  }, [safeRunAction, snapshot]);

  const handleResumeSetup = useCallback(() => {
    void safeRunAction(async (b) => {
      const next = b.resumeWorkspaceSetup ? await b.resumeWorkspaceSetup() : snapshot;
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
      if (next.vm.phase === 'Ready' && !whisperInstalled && !next.plugins.activeInstall) {
        return b.installPlugin('whisper');
      }
      return next;
    });
  }, [safeRunAction, snapshot]);

  const completedStepsCount = (isModelConfigured ? 1 : 0) + (isVmReady ? 1 : 0);

  const handleCopySnippet = (label: string, text: string) => {
    const clip = navigator.clipboard as Clipboard | undefined;
    if (clip) {
      void clip.writeText(text).catch(() => undefined);
    }
    pushToast({
      id: `copy-${label}`,
      text: `${tr.t('common.copied')}: ${label}`,
      tone: 'success',
    });
  };

  const handleTryTip = (tip: CapabilityTip) => {
    setTipsModalOpen(false);
    void safeRunAction((b) => b.navigate(tip.targetScreen, tip.targetState));
  };

  const visibleIncidents = useMemo(
    () => snapshot.incidents.filter((i) => !i.resolved && !dismissedIncidents.includes(i.id)),
    [snapshot.incidents, dismissedIncidents],
  );

  const installedPluginsCount =
    snapshot.plugins.vmServices.filter((s) => s.installed).length +
    snapshot.plugins.vmAddons.filter((a) => a.installed).length;

  const effectiveVmPhase: VmPhase =
    vmActionPending === 'starting' && snapshot.vm.phase !== 'Ready'
      ? 'Starting'
      : snapshot.vm.phase;

  const orbMode: ParticleOrbMode =
    effectiveVmPhase === 'Failed'
      ? 'error'
      : effectiveVmPhase === 'Provisioning' ||
          effectiveVmPhase === 'Starting' ||
          effectiveVmPhase === 'InstallingPlugin'
        ? 'active'
        : effectiveVmPhase === 'Ready'
          ? 'ready'
          : 'idle';

  const heroStatusText =
    vmActionPending === 'stopping'
      ? `${tr.t('common.stop')}…`
      : effectiveVmPhase === 'Starting'
        ? snapshot.vm.bootStageLabel || formatVmPhase('Starting', tr)
        : formatVmPhase(effectiveVmPhase, tr);

  return (
    <div
      className="sen-screen-root sen-home-layout"
      data-layer="Screen_MainSettingsHome"
      data-state={activeState}
      data-testid="screen-home"
      dir={dir}
      lang={snapshot.locale}
    >
      {showDebugBar ? (
        <div className="sen-screen-statebar sen-screen-statebar--subtle">
          <span className="sen-screen-statebar-title">
            <HomeNavIcon size={14} />
            <span>{tr.t('nav.screen.home')}</span>
            <Badge mono>{activeState}</Badge>
          </span>
          <SegmentedControl
            ariaLabel="Home setup state selector"
            value={activeState}
            data-testid="home-state-switcher"
            onChange={(next) => {
              setStepsExpanded(next === 'step2-pairing');
              void safeRunAction((b) => b.setScreenState('screen-home', next));
            }}
            options={SCREEN_STATE_INVENTORY['screen-home'].map((s) => ({
              value: s,
              label: resolveHomeStateLabel(s),
            }))}
          />
        </div>
      ) : null}

      {/* Hero Status Card */}
      <Card
        className={`sen-home-hero-card sen-home-hero-card--${orbMode}`}
        data-layer="HomeHeroStatusCard"
        data-testid="home-hero-card"
      >
        <div className="sen-home-hero">
          <div style={{ display: 'flex', alignItems: 'center', gap: 18, minWidth: 0, flex: '1 1 280px' }}>
            <button
              type="button"
              className="sen-emblem-btn"
              aria-label={tr.t('home.tips.title')}
              data-testid="home-emblem-tips-btn"
              onClick={() => {
                setTipsModalOpen(true);
              }}
            >
              <AiParticleOrb mode={orbMode} size={112} />
            </button>
            <div style={{ minWidth: 0 }}>
              <h2 className="sen-home-hero-title">Dictator</h2>
              <div className="sen-home-status-line" data-testid="home-hero-status">
                <span className={`sen-status-dot sen-status-dot--${orbMode}`} aria-hidden="true" />
                <span>{heroStatusText}</span>
              </div>
            </div>
          </div>

          <div style={{ display: 'inline-flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
            {isSetupPaused ? (
              <>
                <Badge tone="warning" data-testid="home-setup-paused-badge">
                  {tr.t('home.setup.pausedBadge')}
                </Badge>
                <Button
                  variant="primary"
                  icon={<PlayIcon size={14} />}
                  data-testid={!showSetupJourneyCard ? 'home-setup-resume-btn' : undefined}
                  onClick={handleResumeSetup}
                >
                  {tr.t('home.setup.resume')}
                </Button>
              </>
            ) : isSetupActive ? (
              <>
                <Button
                  variant="secondary"
                  disabled
                  aria-busy="true"
                  data-testid="home-vm-starting-btn"
                  icon={<RefreshIcon size={14} />}
                >
                  {snapshot.plugins.activeInstall
                    ? `${snapshot.plugins.activeInstall.addonName}: ${snapshot.plugins.activeInstall.stageName} (${snapshot.plugins.activeInstall.stageIndex}/${snapshot.plugins.activeInstall.stageTotal})`
                    : formatVmPhase(effectiveVmPhase, tr)}
                </Button>
                {!showSetupJourneyCard ? (
                  <Button
                    variant="secondary"
                    icon={<StopSquareIcon size={14} />}
                    data-testid="home-setup-pause-btn"
                    onClick={handlePauseSetup}
                  >
                    {tr.t('home.setup.pause')}
                  </Button>
                ) : null}
              </>
            ) : effectiveVmPhase === 'Failed' ? (
              <Button
                variant="primary"
                icon={<RefreshIcon size={14} />}
                onClick={handleStartVm}
              >
                {tr.t('common.retry')}
              </Button>
            ) : effectiveVmPhase === 'Ready' ? (
              <Button
                variant="secondary"
                disabled={vmActionPending === 'stopping'}
                aria-busy={vmActionPending === 'stopping'}
                icon={<StopSquareIcon size={14} />}
                onClick={handleStopVm}
              >
                {tr.t('common.stop')}
              </Button>
            ) : effectiveVmPhase === 'Stopped' ? (
              <Button
                variant="primary"
                icon={<PlayIcon size={14} />}
                onClick={handleStartVm}
              >
                {tr.t('common.start')}
              </Button>
            ) : !isModelConfigured ? (
              <Button
                variant="primary"
                icon={<SparkleCpuIcon size={14} />}
                onClick={() => {
                  void safeRunAction((b) => b.navigate('screen-model', 'unconfigured'));
                }}
              >
                {tr.t('home.hero.configureModel')}
              </Button>
            ) : (
              <Button
                variant="secondary"
                icon={<SparkleIcon size={14} />}
                onClick={() => {
                  void safeRunAction((b) => b.reopenOobe());
                }}
              >
                {tr.t('oobe.reopenSetupGuide')}
              </Button>
            )}

            <div className="sen-overflow-wrap">
              <Button
                ref={overflowBtnRef}
                variant="secondary"
                aria-label={tr.t('home.hero.overflow')}
                aria-expanded={overflowOpen}
                data-testid="home-overflow-btn"
                icon={<MoreHorizontalIcon size={15} />}
                onClick={() => {
                  setOverflowOpen((o) => !o);
                }}
              />
              <AnchoredMenuPortal
                open={overflowOpen}
                anchorRef={overflowBtnRef}
                onClose={() => {
                  setOverflowOpen(false);
                }}
                align="end"
                minWidth={210}
                className="sen-overflow-menu sen-overflow-menu--portal"
                role="menu"
                data-testid="home-overflow-menu"
              >
                <button
                  type="button"
                  role="menuitem"
                  className="sen-overflow-item"
                  onClick={() => {
                    setOverflowOpen(false);
                    handleRestartVm();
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
                    setOverflowOpen(false);
                    void safeRunAction((b) => b.checkUpdates()).then((res) => {
                      if (res) {
                        pushToast({
                          id: `home-upd-${Date.now()}`,
                          text: res.updates.appUpdateAvailable
                            ? tr.t('toast.updatesChecked')
                            : tr.t('toast.upToDate'),
                          tone: 'info',
                        });
                      }
                    });
                  }}
                >
                  <span>{tr.t('tray.action.checkUpdates')}</span>
                  <UpdatesDownloadIcon size={14} />
                </button>
                <button
                  type="button"
                  role="menuitem"
                  className="sen-overflow-item"
                  onClick={() => {
                    setOverflowOpen(false);
                    setTipsModalOpen(true);
                  }}
                >
                  <span>{tr.t('home.tips.title')}</span>
                  <SparkleIcon size={14} />
                </button>
                <button
                  type="button"
                  role="menuitem"
                  className="sen-overflow-item"
                  data-testid="home-reopen-oobe-btn"
                  onClick={() => {
                    setOverflowOpen(false);
                    void safeRunAction((b) => b.reopenOobe());
                  }}
                >
                  <span>{tr.t('oobe.reopenSetupGuide')}</span>
                  <ChevronRightIcon size={14} />
                </button>
              </AnchoredMenuPortal>
            </div>
          </div>
        </div>
        {snapshot.plugins.activeInstall && !showSetupJourneyCard ? (
          <div style={{ marginTop: 12 }} data-testid="home-active-install-meter">
            <Meter
              value={Math.max(
                0,
                Math.min(100, Math.round(snapshot.plugins.activeInstall.progressPercent)),
              )}
              max={100}
              label={`${snapshot.plugins.activeInstall.addonName}: ${snapshot.plugins.activeInstall.stageName} (${snapshot.plugins.activeInstall.stageIndex}/${snapshot.plugins.activeInstall.stageTotal})`}
              detail={`${Math.max(
                0,
                Math.min(100, Math.round(snapshot.plugins.activeInstall.progressPercent)),
              )}%`}
              tone={isSetupPaused ? 'warning' : 'primary'}
            />
          </div>
        ) : null}
      </Card>

      {/* Setup Journey Card (shown in fresh, step1-ai, step2-pairing) */}
      {showSetupJourneyCard && (
        <Card data-layer="ThreeStepSetupJourneyCard" data-testid="home-setup-journey-card">
          <SectionHeader
            icon={<SparkleIcon size={15} />}
            title={tr.t('home.setup.title')}
            subtitle={tr.t('home.setup.backgroundHint')}
            actions={
              <div style={{ display: 'inline-flex', alignItems: 'center', gap: 8 }}>
                <Button
                  size="sm"
                  variant="ghost"
                  icon={<SparkleIcon size={14} />}
                  onClick={() => {
                    void safeRunAction((b) => b.reopenOobe());
                  }}
                >
                  {tr.t('oobe.reopenSetupGuide')}
                </Button>
                <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--text-secondary)' }}>
                  {completedStepsCount} / 2
                </span>
              </div>
            }
          />

          {/* Step 1: AI Model Provider */}
          <SettingRow
            title={tr.t('home.setup.step2Title')}
            description={
              isModelConfigured
                ? [snapshot.models.activeProviderId, snapshot.models.primaryModelId]
                    .filter(Boolean)
                    .join(' · ') || tr.t('common.done')
                : tr.t('home.setup.step2Missing')
            }
            actions={
              isModelConfigured ? (
                (() => {
                  const authCopy = getAuthStatusCopy(snapshot.locale);
                  const activeAcc =
                    snapshot.models.accounts.find(
                      (a) => a.id === snapshot.models.activeProviderId && a.connected,
                    ) ?? snapshot.models.accounts.find((a) => a.active && a.connected);
                  const statusWord =
                    activeAcc?.authMethod === 'oauth-pkce'
                      ? authCopy.signedInShort
                      : authCopy.connectedShort;
                  return (
                    <span
                      className="sen-home-auth-pill"
                      data-testid="home-auth-status-badge"
                    >
                      <CheckIcon size={12} />
                      <ProviderIcon
                        provider={resolveAuthProviderIcon(
                          activeAcc?.kind ?? snapshot.models.activeProviderId,
                        )}
                        size={13}
                      />
                      <span>
                        {activeAcc ? `${activeAcc.displayName} · ${statusWord}` : statusWord}
                      </span>
                    </span>
                  );
                })()
              ) : (
                <div style={{ display: 'inline-flex', gap: 6, alignItems: 'center', flexWrap: 'wrap' }}>
                  <Button
                    size="sm"
                    variant="primary"
                    icon={<ProviderIcon provider="normahub" size={14} />}
                    data-testid="home-normahub-oauth-btn"
                    onClick={() => {
                      void safeRunAction((b) => b.startNormahubOAuth());
                    }}
                  >
                    {tr.t('home.setup.signInInline')}
                  </Button>
                  <Badge tone="healthy" data-testid="normahub-discounts-badge">
                    {tr.t('model.provider.normahubBadge')}
                  </Badge>
                  <Button
                    size="sm"
                    icon={<SparkleCpuIcon size={14} />}
                    onClick={() => {
                      void safeRunAction((b) => b.navigate('screen-model', 'unconfigured'));
                    }}
                  >
                    {tr.t('home.hero.configureModel')}
                  </Button>
                </div>
              )
            }
          />

          {/* Step 3: Prepare VM with 9-step checklist */}
          <SettingRow
            title={tr.t('home.setup.step3Title')}
            description={
              isSetupPaused
                ? tr.t('oobe.computer.pausedHint')
                : snapshot.plugins.activeInstall
                  ? `${snapshot.plugins.activeInstall.addonName}: ${snapshot.plugins.activeInstall.stageName} (${snapshot.plugins.activeInstall.stageIndex}/${snapshot.plugins.activeInstall.stageTotal})`
                  : snapshot.provisioning.active
                    ? tr.t('home.setup.step3Progress', {
                        pct: Math.round(snapshot.provisioning.progressFraction * 100),
                        step: snapshot.provisioning.currentStep,
                        stepName: snapshot.provisioning.currentLabel || tr.t('home.vmStep.download'),
                        eta: snapshot.provisioning.etaSeconds
                          ? `${Math.floor(snapshot.provisioning.etaSeconds / 60)}:${String(snapshot.provisioning.etaSeconds % 60).padStart(2, '0')}`
                          : '—',
                      })
                    : snapshot.vm.phase === 'Failed' || Boolean(vmDownloadError)
                      ? snapshot.locale === 'ru'
                        ? 'Рабочее пространство не скачалось — подробности и повторная загрузка ниже.'
                        : 'Workspace download failed — see details and retry below.'
                      : tr.t('home.setup.step3Awaiting')
            }
            actions={
              <div style={{ display: 'inline-flex', gap: 6, alignItems: 'center', flexWrap: 'wrap' }}>
                {!isSetupActive && !isSetupPaused && (snapshot.vm.phase === 'Failed' || Boolean(vmDownloadError)) ? (
                  <Badge tone="destructive" data-testid="home-workspace-failed-badge">
                    {snapshot.locale === 'ru' ? 'Не скачалось' : 'Download failed'}
                  </Badge>
                ) : null}
                <Button
                  size="sm"
                  icon={stepsExpanded ? <ChevronDownIcon size={14} /> : <ChevronRightIcon size={14} />}
                  data-testid="home-expand-vm-steps-btn"
                  onClick={() => {
                    setStepsExpanded((v) => !v);
                  }}
                >
                  {stepsExpanded ? tr.t('common.collapse') : tr.t('home.setup.expandSteps')}
                </Button>
                {isSetupPaused ? (
                  <Button
                    size="sm"
                    variant="primary"
                    icon={<PlayIcon size={14} />}
                    data-testid="home-setup-resume-btn"
                    onClick={handleResumeSetup}
                  >
                    {tr.t('home.setup.resume')}
                  </Button>
                ) : isSetupActive ? (
                  <Button
                    size="sm"
                    variant="secondary"
                    icon={<StopSquareIcon size={14} />}
                    data-testid="home-setup-pause-btn"
                    onClick={handlePauseSetup}
                  >
                    {tr.t('home.setup.pause')}
                  </Button>
                ) : (
                  <Button
                    size="sm"
                    variant="primary"
                    icon={<PlayIcon size={14} />}
                    onClick={() => {
                      setStepsExpanded(true);
                      void safeRunAction((b) => b.startProvisioning());
                    }}
                  >
                    {tr.t('home.setup.startSetup')}
                  </Button>
                )}
              </div>
            }
          />

          {(snapshot.provisioning.active ||
            isSetupPaused ||
            snapshot.plugins.activeInstall !== null) && (
            <Meter
              value={
                snapshot.plugins.activeInstall
                  ? Math.max(
                      0,
                      Math.min(100, Math.round(snapshot.plugins.activeInstall.progressPercent)),
                    )
                  : Math.round(snapshot.provisioning.progressFraction * 100)
              }
              max={100}
              label={
                isSetupPaused
                  ? tr.t('home.setup.pausedBadge')
                  : snapshot.plugins.activeInstall
                    ? `${snapshot.plugins.activeInstall.addonName}: ${snapshot.plugins.activeInstall.stageName} (${snapshot.plugins.activeInstall.stageIndex}/${snapshot.plugins.activeInstall.stageTotal})`
                    : snapshot.provisioning.currentLabel || tr.t('home.vmStep.download')
              }
              detail={`${
                snapshot.plugins.activeInstall
                  ? Math.max(
                      0,
                      Math.min(100, Math.round(snapshot.plugins.activeInstall.progressPercent)),
                    )
                  : Math.round(snapshot.provisioning.progressFraction * 100)
              }%`}
              tone={isSetupPaused ? 'warning' : 'primary'}
            />
          )}

          {!isSetupActive &&
          !isSetupPaused &&
          (snapshot.vm.phase === 'Failed' || Boolean(vmDownloadError)) ? (
            <DownloadErrorBanner
              compact
              component="workspace"
              rawError={vmDownloadError}
              locale={snapshot.locale}
              testId="home-workspace-download-error"
              retryTestId="home-workspace-retry-btn"
              onRetry={() => {
                setStepsExpanded(true);
                void safeRunAction((b) => b.startProvisioning());
              }}
            />
          ) : null}

          {stepsExpanded && (
            <div className="sen-vm-checklist" data-testid="home-vm-9step-checklist">
              {VM_9_STEP_KEYS.map((key, idx) => {
                const step = snapshot.provisioning.steps[idx];
                const stepStatus = step?.status ?? 'pending';
                return (
                  <div key={key} className="sen-vm-step-item">
                    <span>{tr.t(key)}</span>
                    <Badge
                      tone={
                        stepStatus === 'done'
                          ? 'healthy'
                          : stepStatus === 'active'
                            ? 'primary'
                            : stepStatus === 'failed'
                              ? 'destructive'
                              : 'neutral'
                      }
                      mono
                    >
                      {stepStatus.toUpperCase()}
                    </Badge>
                  </div>
                );
              })}
            </div>
          )}
        </Card>
      )}

      {/* External AI-Agent Setup Card (fresh state) */}
      {activeState === 'fresh' && (
        <Card data-layer="ExternalAIAgentSetupCard" data-testid="home-external-setup-card">
          <SectionHeader
            icon={<TerminalIcon size={15} />}
            title={tr.t('home.externalSetup.title')}
            subtitle={tr.t('home.externalSetup.instructionsDesc')}
          />
          <div className="sen-code-snippet">
            <span>
              <strong>{tr.t('home.externalSetup.cliCommand')}:</strong>{' '}
              <bdi dir="ltr">dictator-liberated-setup-helper mcp</bdi>
            </span>
            <Button
              size="sm"
              icon={<CopyIcon size={13} />}
              onClick={() => {
                handleCopySnippet('CLI', 'dictator-liberated-setup-helper mcp');
              }}
            >
              {tr.t('common.copy')}
            </Button>
          </div>
          <div className="sen-code-snippet">
            <span>
              <strong>{tr.t('home.externalSetup.mcpSnippet')}:</strong>{' '}
              <bdi dir="ltr">{'{"mcpServers":{"dictator-liberated-setup":{"command":"dictator-liberated-setup-helper","args":["mcp"]}}}'}</bdi>
            </span>
            <Button
              size="sm"
              icon={<CopyIcon size={13} />}
              onClick={() => {
                handleCopySnippet(
                  'MCP JSON',
                  '{"mcpServers":{"dictator-liberated-setup":{"command":"dictator-liberated-setup-helper","args":["mcp"]}}}',
                );
              }}
            >
              {tr.t('common.copy')}
            </Button>
          </div>
          <div className="sen-code-snippet">
            <span>
              <strong>{tr.t('home.externalSetup.doctorCommand')}:</strong>{' '}
              <bdi dir="ltr">dictator-liberated-setup-helper doctor --json</bdi>
            </span>
            <Button
              size="sm"
              icon={<CopyIcon size={13} />}
              onClick={() => {
                handleCopySnippet('Doctor CLI', 'dictator-liberated-setup-helper doctor --json');
              }}
            >
              {tr.t('common.copy')}
            </Button>
          </div>
        </Card>
      )}

      {/* Command Center (step3-ready) */}
      {activeState === 'step3-ready' && (
        <>
          {(snapshot.vm.phase === 'Failed' || Boolean(vmDownloadError)) &&
          !isSetupActive &&
          !isSetupPaused ? (
            <DownloadErrorBanner
              component="workspace"
              rawError={vmDownloadError}
              locale={snapshot.locale}
              testId="home-workspace-download-error"
              retryTestId="home-workspace-retry-btn"
              onRetry={() => {
                void safeRunAction((b) => b.startProvisioning());
              }}
            />
          ) : null}

          {failedAddons.length > 0 ? (
            <div className="sen-screen-stack" data-testid="home-failed-addons-list">
              {failedAddons.map((addon) => (
                <DownloadErrorBanner
                  key={addon.id}
                  compact
                  component={resolveComponentKindFromAddonId(addon.id)}
                  componentName={addon.name}
                  rawError={addon.backoffNote}
                  attemptCount={addon.failureAttempts}
                  locale={snapshot.locale}
                  testId={`home-addon-error-${addon.id}`}
                  retryTestId={`home-addon-retry-${addon.id}`}
                  onRetry={() => {
                    void safeRunAction((b) => b.retryFailedPlugin(addon.id));
                  }}
                />
              ))}
            </div>
          ) : null}

          {/* Clickable Quick Navigation Rows */}
          <Card data-layer="StatusSummaryCard" data-testid="home-status-summary-card">
            <SectionHeader
              icon={<HomeNavIcon size={15} />}
              title={tr.t('home.summary.title')}
              actions={
                <Button
                  size="sm"
                  variant="ghost"
                  data-testid="home-setup-guide-btn"
                  onClick={() => {
                    void safeRunAction((b) => b.reopenOobe());
                  }}
                >
                  {tr.t('oobe.reopenSetupGuide')}
                </Button>
              }
            />
            <SettingRow
              title={tr.t('nav.screen.model')}
              description={snapshot.models.primaryModelId}
              actions={
                <Button
                  size="sm"
                  data-testid="home-nav-model"
                  onClick={() => {
                    void safeRunAction((b) => b.navigate('screen-model', 'configured'));
                  }}
                >
                  {snapshot.models.activeProviderId ?? tr.t('nav.screen.model')} ›
                </Button>
              }
            />
            <SettingRow
              title={tr.t('nav.screen.plugins')}
              description={tr.t('counts.plugins', { count: installedPluginsCount })}
              actions={
                <Button
                  size="sm"
                  data-testid="home-nav-plugins"
                  onClick={() => {
                    void safeRunAction((b) => b.navigate('screen-plugins', 'install-progress'));
                  }}
                >
                  {installedPluginsCount} ›
                </Button>
              }
            />
            <SettingRow
              title={tr.t('nav.screen.memory')}
              description={tr.t('counts.memories', { count: snapshot.memory.savedMemories.length })}
              actions={
                <Button
                  size="sm"
                  data-testid="home-nav-memory"
                  onClick={() => {
                    void safeRunAction((b) => b.navigate('screen-memory', 'saved-memories'));
                  }}
                >
                  {snapshot.memory.deepMemoryEnabled
                    ? isRu
                      ? 'Глубокая память'
                      : 'Deep active'
                    : isRu
                      ? 'Локально'
                      : 'Local'}{' '}
                  ›
                </Button>
              }
            />
            <SettingRow
              title={tr.t('nav.screen.secrets')}
              description={tr.t('counts.secrets', { count: snapshot.secrets.storedSecrets.length })}
              actions={
                <Button
                  size="sm"
                  data-testid="home-nav-secrets"
                  onClick={() => {
                    void safeRunAction((b) => b.navigate('screen-secrets', 'stored-masked'));
                  }}
                >
                  {snapshot.secrets.storedSecrets.length} ›
                </Button>
              }
            />
          </Card>

          <div className="sen-grid-2">
            {/* Presence Toggles */}
            <Card data-layer="ApplicationPresenceCard" data-testid="home-presence-card">
              <SectionHeader icon={<SlidersIcon size={15} />} title={tr.t('home.presence.title')} />
              <SettingRow
                title={tr.t('home.presence.launchAtLogin')}
                actions={
                  <Switch
                    checked={snapshot.presence.launchAtLogin}
                    label={tr.t('home.presence.launchAtLogin')}
                    onChange={(checked) => {
                      void safeRunAction((b) => b.setPresencePrefs({ launchAtLogin: checked })).then(
                        (res) => {
                          if (res) {
                            pushToast({
                              id: `home-presence-login-${Date.now()}`,
                              text: tr.t('toast.settingsSaved'),
                              tone: 'success',
                            });
                          }
                        },
                      );
                    }}
                  />
                }
              />
              <SettingRow
                title={tr.t('home.presence.autoStartVm')}
                actions={
                  <Switch
                    checked={snapshot.presence.autoStartVm ?? true}
                    label={tr.t('home.presence.autoStartVm')}
                    onChange={(checked) => {
                      void safeRunAction((b) => b.setPresencePrefs({ autoStartVm: checked })).then(
                        (res) => {
                          if (res) {
                            pushToast({
                              id: `home-presence-vm-${Date.now()}`,
                              text: tr.t('toast.settingsSaved'),
                              tone: 'success',
                            });
                          }
                        },
                      );
                    }}
                  />
                }
              />
            </Card>

            {/* Live Desktop Preview */}
            <Card data-layer="LiveDesktopPreviewCard">
              <SectionHeader
                icon={<ComputerVmIcon size={15} />}
                title={tr.t('home.desktopPreview.title')}
                actions={
                  <Button
                    size="sm"
                    icon={<HostDesktopIcon size={14} />}
                    onClick={() => {
                      void safeRunAction((b) => b.navigate('screen-computer', 'passive-thumbnail'));
                    }}
                  >
                    {tr.t('common.open')}
                  </Button>
                }
              />
              <Card variant="dashed">
                <div style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
                  {tr.t('home.desktopPreview.placeholder')}
                </div>
              </Card>
            </Card>
          </div>

          <TipViewer onTryTip={handleTryTip} locale={snapshot.locale} compact />
        </>
      )}

      {/* Error & Recovery View */}
      {activeState === 'error-recovery' && (
        <div className="sen-screen-stack">
          <Card data-layer="IncidentsCard" data-testid="home-incidents-card">
            <SectionHeader
              icon={<InfoCircleIcon size={15} />}
              title={tr.t('home.incidents.title')}
              actions={
                <div style={{ display: 'inline-flex', gap: 6 }}>
                  <Button
                    size="sm"
                    icon={<ActivityIcon size={14} />}
                    onClick={() => {
                      void safeRunAction((b) => b.navigate('screen-computer', 'activity-log'));
                    }}
                  >
                    {tr.t('computer.tab.activity')}
                  </Button>
                  {visibleIncidents.length > 0 ? (
                    <Button
                      size="sm"
                      icon={<CheckIcon size={14} />}
                      onClick={() => {
                        setDismissedIncidents((prev) => [
                          ...prev,
                          ...visibleIncidents.map((i) => i.id),
                        ]);
                      }}
                    >
                      {tr.t('common.dismissAll')}
                    </Button>
                  ) : null}
                </div>
              }
            />
            {visibleIncidents.length === 0 ? (
              <div style={{ fontSize: 12.5, color: 'var(--text-secondary)' }}>
                {tr.t('counts.incidents', { count: 0 })}
              </div>
            ) : (
              visibleIncidents.map((inc) => (
                <SettingRow
                  key={inc.id}
                  title={`${inc.title} (x${inc.count})`}
                  description={inc.detail}
                  actions={
                    <div style={{ display: 'inline-flex', gap: 6 }}>
                      <Button
                        size="sm"
                        variant="primary"
                        icon={<WrenchIcon size={14} />}
                        onClick={() => {
                          void safeRunAction((b) => b.navigate('screen-updates', 'update-available'));
                        }}
                      >
                        {tr.t('home.incidents.repairAgent')}
                      </Button>
                      <Button
                        size="sm"
                        icon={<CloseXIcon size={14} />}
                        onClick={() => {
                          setDismissedIncidents((prev) => [...prev, inc.id]);
                        }}
                      >
                        {tr.t('common.dismiss')}
                      </Button>
                    </div>
                  }
                />
              ))
            )}
          </Card>
        </div>
      )}

      {/* App & Desktop Settings */}
      <Card data-layer="AppDesktopSettingsCard" data-testid="home-desktop-settings-card">
        <SectionHeader
          icon={<SlidersIcon size={15} />}
          title={tr.t('desktopSettings.title')}
          subtitle={tr.t('desktopSettings.subtitle')}
        />

        <SettingRow
          icon={<TerminalIcon size={15} />}
          title={tr.t('desktopSettings.shortcut.title')}
          description={
            shortcutStatus?.detail ||
            tr.t('desktopSettings.shortcut.desc')
          }
          actions={
            <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
              <Badge
                tone={
                  shortcutStatus &&
                  shortcutStatus.active &&
                  (shortcutStatus.backend === 'system' || shortcutStatus.backend === 'portal')
                    ? 'healthy'
                    : 'neutral'
                }
              >
                {shortcutStatus &&
                shortcutStatus.active &&
                (shortcutStatus.backend === 'system' || shortcutStatus.backend === 'portal')
                  ? tr.t('desktopSettings.shortcut.activeStatus')
                  : tr.t('desktopSettings.shortcut.inAppStatus')}
              </Badge>
              {bridge.bindDictationShortcut ? (
                <Button
                  size="sm"
                  variant="primary"
                  icon={<LinkIcon size={14} />}
                  data-testid="home-register-shortcut-btn"
                  onClick={() => {
                    void bridge
                      .bindDictationShortcut?.()
                      .then((st) => {
                        setShortcutStatus(st);
                        pushToast({
                          id: `home-bind-shortcut-${Date.now()}`,
                          text: st.detail || tr.t('desktopSettings.shortcut.activeStatus'),
                          tone: 'success',
                        });
                      })
                      .catch((err: unknown) => {
                        pushToast({
                          id: `home-bind-err-${Date.now()}`,
                          text: err instanceof Error ? err.message : String(err),
                          tone: 'error',
                        });
                      });
                  }}
                >
                  {tr.t('desktopSettings.shortcut.registerBtn')}
                </Button>
              ) : null}
            </div>
          }
        />

        {shortcutStatus?.manualSnippet?.trim() ? (
          <SettingRow
            title={tr.t('desktopSettings.shortcut.manualLabel')}
            actions={
              <code className="sen-code-snippet" style={{ padding: '4px 8px', whiteSpace: 'pre-wrap' }}>
                <bdi dir="ltr">{shortcutStatus.manualSnippet.trim()}</bdi>
              </code>
            }
          />
        ) : null}

        <SettingRow
          title={tr.t('desktopSettings.portals.hud')}
          description={tr.t('desktopSettings.portals.hudDesc')}
          actions={
            <Switch
              checked={desktopSettings.hudOverlayEnabled}
              label={tr.t('desktopSettings.portals.hud')}
              data-testid="switch-desktop-hud-overlay"
              onChange={(checked) => {
                updateDesktopSettings({ hudOverlayEnabled: checked });
              }}
            />
          }
        />

        <SettingRow
          title={tr.t('desktopSettings.portals.confirm')}
          description={tr.t('desktopSettings.portals.confirmDesc')}
          actions={
            <Switch
              checked={desktopSettings.confirmOverlayEnabled}
              label={tr.t('desktopSettings.portals.confirm')}
              data-testid="switch-desktop-confirm-overlay"
              onChange={(checked) => {
                updateDesktopSettings({ confirmOverlayEnabled: checked });
              }}
            />
          }
        />

        <SettingRow
          title={tr.t('desktopSettings.portals.replyToast')}
          description={tr.t('desktopSettings.portals.replyToastDesc')}
          actions={
            <Switch
              checked={desktopSettings.replyToastEnabled}
              label={tr.t('desktopSettings.portals.replyToast')}
              data-testid="switch-desktop-reply-toast"
              onChange={(checked) => {
                updateDesktopSettings({ replyToastEnabled: checked });
              }}
            />
          }
        />

        <SettingRow
          title={tr.t('desktopSettings.portals.trayPopover')}
          description={tr.t('desktopSettings.portals.trayPopoverDesc')}
          actions={
            <Switch
              checked={desktopSettings.trayPopoverEnabled}
              label={tr.t('desktopSettings.portals.trayPopover')}
              data-testid="switch-desktop-tray-popover"
              onChange={(checked) => {
                updateDesktopSettings({ trayPopoverEnabled: checked });
              }}
            />
          }
        />

        <SettingRow
          title={tr.t('desktopSettings.rendering.transparency')}
          actions={
            <SegmentedControl<OverlayTransparencyMode>
              ariaLabel={tr.t('desktopSettings.rendering.transparency')}
              value={desktopSettings.overlayTransparency}
              data-testid="desktop-settings-transparency"
              options={[
                { value: 'auto', label: tr.t('desktopSettings.rendering.transparencyAuto') },
                {
                  value: 'transparent',
                  label: tr.t('desktopSettings.rendering.transparencyTransparent'),
                },
                { value: 'solid', label: tr.t('desktopSettings.rendering.transparencySolid') },
              ]}
              onChange={(value) => {
                updateDesktopSettings({ overlayTransparency: value });
              }}
            />
          }
        />

        <SettingRow
          title={tr.t('desktopSettings.rendering.alwaysOnTop')}
          description={tr.t('desktopSettings.rendering.alwaysOnTopDesc')}
          actions={
            <Switch
              checked={desktopSettings.overlaysAlwaysOnTop}
              label={tr.t('desktopSettings.rendering.alwaysOnTop')}
              data-testid="switch-desktop-always-on-top"
              onChange={(checked) => {
                updateDesktopSettings({ overlaysAlwaysOnTop: checked });
              }}
            />
          }
        />

        <SettingRow
          title={tr.t('desktopSettings.rendering.graphics')}
          description={tr.t('desktopSettings.rendering.restartHint')}
          actions={
            <SegmentedControl<GraphicsAccelerationMode>
              ariaLabel={tr.t('desktopSettings.rendering.graphics')}
              value={desktopSettings.graphicsAcceleration}
              data-testid="desktop-settings-graphics"
              options={[
                { value: 'auto', label: tr.t('desktopSettings.rendering.graphicsAuto') },
                { value: 'hardware', label: tr.t('desktopSettings.rendering.graphicsHardware') },
                {
                  value: 'compatibility',
                  label: tr.t('desktopSettings.rendering.graphicsCompatibility'),
                },
              ]}
              onChange={(value) => {
                updateDesktopSettings({ graphicsAcceleration: value });
              }}
            />
          }
        />

        <SettingRow
          title={tr.t('desktopSettings.startup.minimizeToTray')}
          description={tr.t('desktopSettings.startup.minimizeToTrayDesc')}
          actions={
            <Switch
              checked={desktopSettings.minimizeToTray}
              label={tr.t('desktopSettings.startup.minimizeToTray')}
              data-testid="switch-desktop-minimize-tray"
              onChange={(checked) => {
                updateDesktopSettings({ minimizeToTray: checked });
              }}
            />
          }
        />

        <SettingRow
          title={tr.t('desktopSettings.startup.launchAtLogin')}
          description={tr.t('desktopSettings.startup.launchAtLoginDesc')}
          actions={
            <Switch
              checked={desktopSettings.launchAtLogin}
              label={tr.t('desktopSettings.startup.launchAtLogin')}
              data-testid="switch-desktop-launch-login"
              onChange={(checked) => {
                updateDesktopSettings({ launchAtLogin: checked });
              }}
            />
          }
        />
      </Card>

      <ModalSheet
        open={tipsModalOpen}
        title={tr.t('home.tips.title')}
        onClose={() => {
          setTipsModalOpen(false);
        }}
        maxWidthPx={760}
        data-testid="home-tips-modal"
      >
        <TipViewer onTryTip={handleTryTip} locale={snapshot.locale} />
      </ModalSheet>
    </div>
  );
}
