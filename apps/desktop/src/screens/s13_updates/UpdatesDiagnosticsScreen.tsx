import { useMemo } from 'react';
import { createTranslator } from '@dictator-liberated/i18n';
import {
  SCREEN_STATE_INVENTORY,
  useBridge,
  type AnyScreenStateId,
  type ScreenId,
  type UpdatesDiagnosticsState,
  type UpdatesStateId,
} from '../../bridge';
import {
  Badge,
  Button,
  Card,
  CheckCircleIcon,
  CopyIcon,
  DownloadErrorBanner,
  ExternalLinkIcon,
  FolderIcon,
  InfoCircleIcon,
  Meter,
  PackageIcon,
  RefreshIcon,
  SectionHeader,
  SettingRow,
  SlidersIcon,
  Switch,
  Tabs,
  UpdatesDownloadIcon,
  WarningTriangleIcon,
} from '../../components/ui';
import { useMotion } from '../../theme';
import '../s09_s15_styles.css';

export interface UpdatesDiagnosticsScreenProps {
  readonly stateOverride?: UpdatesStateId;
  readonly highlightedSetting?: string;
  readonly onNavigateScreen?: (screen: ScreenId, state?: AnyScreenStateId) => void;
}

const UPDATES_STATES = SCREEN_STATE_INVENTORY['screen-updates'];

const STATE_LABELS: Record<UpdatesStateId, string> = {
  'up-to-date': 'Up to Date',
  'update-available': 'Update Available',
  'downloading-verifying': 'Verifying',
  'ready-restart': 'Ready Restart',
  'idle-auto-update': 'Idle Policy',
  'diagnostics-about': 'Diagnostics',
};

type InstallStrategy =
  | 'windows-exe'
  | 'windows-msi'
  | 'linux-deb'
  | 'linux-rpm'
  | 'manual-release-page';

type ExtendedUpdatesState = UpdatesDiagnosticsState & {
  readonly releaseNotes?: string | null;
  readonly releaseUrl?: string | null;
  readonly installStrategy?: InstallStrategy | null;
  readonly assetName?: string | null;
  readonly updateError?: string | null;
};

function formatInstallStrategyLabel(strategy: InstallStrategy | null | undefined): string {
  switch (strategy) {
    case 'windows-exe':
    case 'windows-msi':
      return 'Windows Installer (.exe/.msi)';
    case 'linux-deb':
      return 'APT (.deb)';
    case 'linux-rpm':
      return 'DNF (.rpm)';
    case 'manual-release-page':
    default:
      return 'GitHub Release';
  }
}

function isNativeInstallStrategy(strategy: InstallStrategy | null | undefined): boolean {
  return (
    strategy === 'windows-exe' ||
    strategy === 'windows-msi' ||
    strategy === 'linux-deb' ||
    strategy === 'linux-rpm'
  );
}

export function UpdatesDiagnosticsScreen({
  stateOverride,
  highlightedSetting,
}: UpdatesDiagnosticsScreenProps) {
  const { snapshot, runAction, pushToast } = useBridge();
  const { reducedMotion } = useMotion();
  const tr = useMemo(() => createTranslator(snapshot.locale), [snapshot.locale]);
  const isRu = snapshot.locale === 'ru';

  const activeState: UpdatesStateId = stateOverride ?? snapshot.activeStates['screen-updates'];
  const upd = snapshot.updates as ExtendedUpdatesState;

  const isDebugStateBarVisible =
    import.meta.env.DEV &&
    typeof window !== 'undefined' &&
    new URLSearchParams(window.location.search).get('debug') === '1';

  const handleActionError = (err: unknown) => {
    pushToast({
      id: `updates-err-${Date.now()}`,
      text: err instanceof Error ? err.message : String(err),
      tone: 'error',
    });
  };

  const switchState = (next: UpdatesStateId) => {
    void runAction((b) => b.setScreenState('screen-updates', next)).catch(handleActionError);
  };

  const activeTab: 'updates' | 'diagnostics-about' =
    activeState === 'diagnostics-about' ? 'diagnostics-about' : 'updates';

  const versionSummaryLine = useMemo(() => {
    const parts: string[] = [
      upd.appBuild > 0
        ? `App: v${upd.appVersion} (Build ${upd.appBuild})`
        : `App: v${upd.appVersion}`,
    ];
    if (upd.gitCommit?.trim()) {
      parts.push(`Commit: ${upd.gitCommit.trim()}`);
    }
    if (upd.agentVersion?.trim()) {
      parts.push(`Agent: ${upd.agentVersion.trim()}`);
    }
    if (upd.hostOsLabel?.trim()) {
      parts.push(`Host OS: ${upd.hostOsLabel.trim()}`);
    }
    return parts.join(' · ');
  }, [upd.appVersion, upd.appBuild, upd.gitCommit, upd.agentVersion, upd.hostOsLabel]);

  const lastCheckedText =
    upd.lastCheckedLabel?.trim() || (isRu ? 'Ещё не проверялось' : 'Not checked yet');
  const updateErrorText = upd.updateError?.trim() || null;
  const releaseNotesText = upd.releaseNotes?.trim() || null;
  const releaseUrl = upd.releaseUrl?.trim() || null;

  const handleCopyAboutSummary = () => {
    const clip =
      typeof navigator !== 'undefined' ? (navigator.clipboard as Clipboard | undefined) : undefined;
    if (clip) {
      void clip.writeText(versionSummaryLine).catch(() => undefined);
    }
    pushToast({
      id: `copy-about-${Date.now()}`,
      text: tr.t('common.copied'),
      tone: 'success',
    });
  };

  return (
    <div
      className="sen-screen-root motion-panel"
      data-layer="Screen_UpdatesDiagnostics"
      data-screen="screen-updates"
      data-state={activeState}
      data-reduced-motion={reducedMotion ? 'true' : 'false'}
      dir={tr.direction}
    >
      {isDebugStateBarVisible ? (
        <div className="sen-screen-statebar">
          <span className="sen-screen-statebar-title">
            <UpdatesDownloadIcon size={15} />
            <span>{tr.t('nav.screen.updates')}</span>
          </span>
          <div className="sen-state-pills" role="group" aria-label="Updates screen states">
            {UPDATES_STATES.map((st) => (
              <button
                key={st}
                type="button"
                data-state-switch={st}
                aria-pressed={activeState === st}
                className={['sen-state-pill', activeState === st ? 'is-active' : '']
                  .filter(Boolean)
                  .join(' ')}
                onClick={() => {
                  switchState(st);
                }}
              >
                {STATE_LABELS[st]}
              </button>
            ))}
          </div>
        </div>
      ) : null}

      <Tabs<'updates' | 'diagnostics-about'>
        ariaLabel="Updates and diagnostics sections"
        value={activeTab}
        onChange={(tab) => {
          switchState(tab === 'diagnostics-about' ? 'diagnostics-about' : 'up-to-date');
        }}
        items={[
          { id: 'updates', label: tr.t('updates.tab.updates') },
          { id: 'diagnostics-about', label: tr.t('updates.tab.diagnosticsAbout') },
        ]}
      />

      {/* State: up-to-date */}
      {activeState === 'up-to-date' ? (
        <div className="sen-stack" data-state="up-to-date">
          {updateErrorText ? (
            <DownloadErrorBanner
              component="app-update"
              rawError={updateErrorText}
              locale={snapshot.locale}
              testId="updates-error-alert"
              retryTestId="updates-error-retry-btn"
              onRetry={() => {
                void runAction((b) =>
                  upd.appUpdateAvailable ? b.installAppUpdate() : b.checkUpdates(),
                ).catch(handleActionError);
              }}
            />
          ) : null}

          <Card>
            <SectionHeader
              icon={<UpdatesDownloadIcon size={16} />}
              title={tr.t('updates.app.title')}
              actions={
                <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
                  {upd.installStrategy ? (
                    <Badge mono>{formatInstallStrategyLabel(upd.installStrategy)}</Badge>
                  ) : upd.hostOsLabel?.trim() ? (
                    <Badge mono>{upd.hostOsLabel}</Badge>
                  ) : null}
                  {updateErrorText ? (
                    <Badge tone="destructive" data-testid="updates-failed-badge">
                      {snapshot.locale === 'ru' ? 'Не скачалось' : 'Download failed'}
                    </Badge>
                  ) : (
                    <Badge tone="healthy">{tr.t('updates.badge.upToDate')}</Badge>
                  )}
                </div>
              }
            />
            <SettingRow
              icon={<UpdatesDownloadIcon size={15} />}
              title={`${isRu ? 'Версия' : 'Version'} ${upd.appVersion}${upd.appBuild > 0 ? ` (${isRu ? 'Сборка' : 'Build'} ${upd.appBuild})` : ''}`}
              description={`${isRu ? 'Последняя проверка:' : 'Last checked:'} ${lastCheckedText}${upd.installStrategy && upd.hostOsLabel?.trim() ? ` · ${upd.hostOsLabel}` : ''}`}
              actions={
                <div style={{ display: 'inline-flex', gap: 6, flexWrap: 'wrap' }}>
                  <Button
                    size="sm"
                    data-testid="updates-reopen-oobe-btn"
                    onClick={() => {
                      void runAction((b) => b.reopenOobe()).catch(handleActionError);
                    }}
                  >
                    {tr.t('oobe.reopenSetupGuide')}
                  </Button>
                  <Button
                    size="sm"
                    icon={<RefreshIcon size={14} />}
                    data-testid="updates-check-now-btn"
                    onClick={() => {
                      void runAction((b) => b.checkUpdates())
                        .then((updatedSnap) => {
                          pushToast({
                            id: `upd-check-${Date.now()}`,
                            text: updatedSnap.updates.appUpdateAvailable
                              ? tr.t('toast.updatesChecked')
                              : tr.t('toast.upToDate'),
                            tone: 'info',
                          });
                        })
                        .catch(handleActionError);
                    }}
                  >
                    {tr.t('common.check')}
                  </Button>
                </div>
              }
            />
            <SettingRow
              icon={<SlidersIcon size={15} />}
              title={tr.t('updates.app.autoDownload')}
              actions={
                <Switch
                  label={tr.t('updates.app.autoDownload')}
                  checked={upd.autoInstallAppUpdates}
                  data-testid="switch-auto-app-update"
                  onChange={(checked) => {
                    void runAction((b) =>
                      b.setUpdatePrefs({ autoInstallAppUpdates: checked }),
                    )
                      .then(() => {
                        pushToast({
                          id: `upd-auto-${Date.now()}`,
                          text: tr.t('toast.settingsSaved'),
                          tone: 'success',
                        });
                      })
                      .catch(handleActionError);
                  }}
                />
              }
            />
          </Card>
        </div>
      ) : null}

      {/* State: update-available */}
      {activeState === 'update-available' ? (
        <div className="sen-stack" data-state="update-available">
          {updateErrorText ? (
            <DownloadErrorBanner
              component="app-update"
              rawError={updateErrorText}
              locale={snapshot.locale}
              testId="updates-error-alert"
              retryTestId="updates-error-retry-btn"
              onRetry={() => {
                void runAction((b) => b.installAppUpdate()).catch(handleActionError);
              }}
            />
          ) : null}

          <Card>
            <SectionHeader
              icon={<PackageIcon size={16} />}
              title={tr.t('updates.app.discovered')}
              actions={
                <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
                  <Badge mono data-testid="updates-install-strategy-badge">
                    {formatInstallStrategyLabel(upd.installStrategy)}
                  </Badge>
                </div>
              }
            />
            <SettingRow
              icon={<UpdatesDownloadIcon size={15} />}
              title={`v${upd.appUpdateAvailable ?? '—'}${upd.appUpdateBuild !== null ? ` (Build ${upd.appUpdateBuild})` : ''}`}
              description={upd.assetName?.trim() || undefined}
              actions={
                <div style={{ display: 'inline-flex', gap: 6, flexWrap: 'wrap' }}>
                  {releaseUrl ? (
                    <Button
                      size="sm"
                      icon={<ExternalLinkIcon size={14} />}
                      data-testid="updates-release-url-btn"
                      onClick={() => {
                        void runAction((b) =>
                          b.openExternalUrl(releaseUrl).then(() => snapshot),
                        ).catch(handleActionError);
                      }}
                    >
                      {tr.t('updates.releaseNotes')}
                    </Button>
                  ) : null}
                  <Button
                    variant="primary"
                    size="sm"
                    icon={<UpdatesDownloadIcon size={14} />}
                    data-testid="download-app-update-btn"
                    onClick={() => {
                      void runAction((b) => b.installAppUpdate()).catch(handleActionError);
                    }}
                  >
                    {isNativeInstallStrategy(upd.installStrategy)
                      ? tr.t('updates.app.downloadBtn')
                      : tr.t('updates.openReleasePage')}
                  </Button>
                </div>
              }
            />
            {releaseNotesText ? (
              <div
                className="sen-callout-accent"
                data-testid="updates-release-notes"
                style={{ fontSize: 12, whiteSpace: 'pre-wrap', lineHeight: 1.5 }}
              >
                {releaseNotesText}
              </div>
            ) : null}
          </Card>
        </div>
      ) : null}

      {/* State: downloading-verifying */}
      {activeState === 'downloading-verifying' ? (
        <div className="sen-stack" data-state="downloading-verifying">
          <Card>
            <SectionHeader
              icon={<UpdatesDownloadIcon size={16} />}
              title={tr.t('updates.downloading.title', {
                version: upd.appUpdateAvailable ? `v${upd.appUpdateAvailable}` : '',
              })}
              subtitle={upd.assetName?.trim() || tr.t('updates.downloading.desc')}
              actions={
                <Badge tone="primary" mono>
                  {upd.verifyingSignatures
                    ? isRu
                      ? 'ПРОВЕРКА SHA-256'
                      : 'SHA-256 VERIFYING'
                    : isRu
                      ? 'ЗАГРУЗКА'
                      : 'DOWNLOADING'}
                </Badge>
              }
            />
            <Meter
              value={upd.downloadProgressPercent ?? 0}
              max={100}
              label={
                upd.verifyingSignatures
                  ? isRu
                    ? 'Проверка контрольной суммы SHA-256'
                    : 'Verifying SHA-256 checksum'
                  : isRu
                    ? 'Загрузка пакета приложения'
                    : 'Downloading desktop app package'
              }
              detail={`${upd.downloadProgressPercent ?? 0}%`}
              tone="primary"
            />
          </Card>
        </div>
      ) : null}

      {/* State: ready-restart */}
      {activeState === 'ready-restart' ? (
        <div className="sen-stack" data-state="ready-restart">
          <Card variant="alert">
            <SectionHeader
              icon={<CheckCircleIcon size={16} />}
              title={tr.t('updates.readyRestart.title', {
                version: upd.appUpdateAvailable ? `v${upd.appUpdateAvailable}` : '',
              })}
              subtitle={
                isRu
                  ? 'Установится при простое и перезапустит приложение.'
                  : 'Installs when idle and restarts the app.'
              }
              actions={
                <Button
                  variant="primary"
                  size="sm"
                  icon={<UpdatesDownloadIcon size={14} />}
                  data-testid="install-restart-btn"
                  onClick={() => {
                    void runAction((b) => b.installAppUpdate())
                      .then(() => {
                        pushToast({
                          id: `upd-restart-${Date.now()}`,
                          text: isRu
                            ? 'Обновление готово к перезапуску'
                            : 'Staged update ready for restart',
                          tone: 'success',
                        });
                      })
                      .catch(handleActionError);
                  }}
                >
                  {tr.t('updates.readyRestart.btn')}
                </Button>
              }
            />
          </Card>
        </div>
      ) : null}

      {/* State: idle-auto-update */}
      {activeState === 'idle-auto-update' ? (
        <div className="sen-stack" data-state="idle-auto-update">
          <Card>
            <SectionHeader
              icon={<SlidersIcon size={16} />}
              title={tr.t('updates.idlePolicy.title')}
            />
            <SettingRow
              icon={<UpdatesDownloadIcon size={15} />}
              title={tr.t('updates.app.autoDownload')}
              description={
                isRu
                  ? 'Автоматически загружает и подготавливает проверенные обновления приложения.'
                  : 'Automatically downloads and prepares verified desktop updates.'
              }
              actions={
                <Switch
                  label={tr.t('updates.app.autoDownload')}
                  checked={upd.autoInstallAppUpdates}
                  onChange={(checked) => {
                    void runAction((b) =>
                      b.setUpdatePrefs({ autoInstallAppUpdates: checked }),
                    )
                      .then(() => {
                        pushToast({
                          id: `upd-auto-idle-${Date.now()}`,
                          text: tr.t('toast.settingsSaved'),
                          tone: 'success',
                        });
                      })
                      .catch(handleActionError);
                  }}
                />
              }
            />
            {upd.lastRollbackBlamedTag ? (
              <SettingRow
                icon={<InfoCircleIcon size={15} />}
                title={isRu ? 'Пропущенный релиз' : 'Skipped release'}
                actions={
                  <span className="sen-badge sen-badge--mono">
                    <bdi dir="ltr">{upd.lastRollbackBlamedTag}</bdi>
                  </span>
                }
              />
            ) : null}
          </Card>
        </div>
      ) : null}

      {/* State: diagnostics-about */}
      {activeState === 'diagnostics-about' ? (
        <div className="sen-stack" data-state="diagnostics-about">
          <Card>
            <SectionHeader
              icon={<FolderIcon size={16} />}
              title={tr.t('updates.diagnostics.title')}
              subtitle={tr.t('updates.diagnostics.desc')}
              actions={
                <Button
                  variant="primary"
                  size="sm"
                  icon={<UpdatesDownloadIcon size={14} />}
                  data-testid="export-diagnostics-zip-btn"
                  onClick={() => {
                    void runAction((b) => b.exportDiagnosticsBundle())
                      .then(() => {
                        pushToast({
                          id: `upd-diag-${Date.now()}`,
                          text: tr.t('toast.diagnosticsExported'),
                          tone: 'success',
                        });
                      })
                      .catch(handleActionError);
                  }}
                >
                  {tr.t('updates.diagnostics.exportBtn')}
                </Button>
              }
            />
            {snapshot.lastDiagnosticsExportPath ? (
              <div className="sen-callout-accent" data-testid="diagnostics-export-path">
                {isRu ? 'Экспортированный архив:' : 'Exported bundle:'}{' '}
                <bdi dir="ltr" className="sen-badge sen-badge--mono">
                  {snapshot.lastDiagnosticsExportPath}
                </bdi>
              </div>
            ) : null}
          </Card>

          <Card id="about-summary" className={highlightedSetting === 'about' ? 'sen-card--alert' : ''}>
            <SectionHeader
              icon={<InfoCircleIcon size={16} />}
              title={tr.t('updates.about.title')}
              actions={
                <div style={{ display: 'inline-flex', gap: 6, flexWrap: 'wrap' }}>
                  <Button
                    size="sm"
                    icon={<CopyIcon size={14} />}
                    data-testid="copy-about-summary-btn"
                    onClick={handleCopyAboutSummary}
                  >
                    {tr.t('common.copy')}
                  </Button>
                  <Button
                    size="sm"
                    data-testid="updates-reopen-oobe-diag-btn"
                    onClick={() => {
                      void runAction((b) => b.reopenOobe()).catch(handleActionError);
                    }}
                  >
                    {tr.t('oobe.reopenSetupGuide')}
                  </Button>
                </div>
              }
            />
            <div className="sen-mono-block" data-testid="about-version-summary">
              <bdi dir="ltr">{versionSummaryLine}</bdi>
            </div>
          </Card>
        </div>
      ) : null}
    </div>
  );
}
