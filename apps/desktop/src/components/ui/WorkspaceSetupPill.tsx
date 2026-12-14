import { createTranslator, type SupportedLocale } from '@dictator-liberated/i18n';
import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import type { ProvisioningState, VmAddonInstallProgress, VmPhase } from '../../bridge/types';
import {
  describeDownloadFailure,
  resolveComponentKindFromAddonId,
} from '../../utils/downloadErrors';
import { isWindowBackgrounded } from '../../utils/windowVisibility';
import {
  CheckIcon,
  CloseXIcon,
  ComputerVmIcon,
  HardDriveIcon,
  MicIcon,
  PlayIcon,
  RefreshIcon,
  StopSquareIcon,
  UpdatesDownloadIcon,
  WarningTriangleIcon,
} from './Icons';

export interface WorkspacePillFailedAddon {
  readonly id: string;
  readonly name: string;
  readonly error: string;
  readonly attempts?: number;
}

export interface WorkspaceSetupPillProps {
  readonly active: boolean;
  readonly paused?: boolean;
  readonly locale?: SupportedLocale;
  readonly installWhisper: boolean;
  readonly error: string | null;
  readonly failedAddon?: WorkspacePillFailedAddon | null;
  readonly completedAt: number | null;
  readonly dismissed: boolean;
  readonly vmPhase: VmPhase;
  readonly provisioning: ProvisioningState;
  readonly activeInstall: VmAddonInstallProgress | null;
  readonly whisperInstalled: boolean;
  readonly desktopInstalled?: boolean;
  readonly consoleLines?: readonly string[];
  readonly bootStageLabel?: string | null;
  readonly bootProgressPercent?: number | null;
  readonly onOpenComputer: () => void;
  readonly onPause?: () => void;
  readonly onResume?: () => void;
  readonly onRetry: () => void;
  readonly onRetryAddon?: (addonId: string) => void;
  readonly onDismiss: () => void;
}

type StepStatus = 'done' | 'active' | 'paused' | 'pending' | 'error';

interface SetupStepRow {
  readonly id: string;
  readonly label: string;
  readonly detail?: string | null;
  readonly icon: ReactNode;
  readonly status: StepStatus;
  readonly percent?: number | null;
}

function extractDownloadSizeDetail(rawLabel: string): string | null {
  const match = /\(([^()]*MB[^()]*)\)/i.exec(rawLabel);
  if (!match || !match[1]) return null;
  return match[1].split('·')[0]?.trim() || null;
}

function formatElapsed(totalSeconds: number): string {
  const mins = Math.floor(totalSeconds / 60);
  const secs = totalSeconds % 60;
  return `${String(mins).padStart(2, '0')}:${String(secs).padStart(2, '0')}`;
}

function classifyLogLine(line: string): 'error' | 'stage' | 'normal' {
  const lower = line.toLowerCase();
  if (
    lower.includes('error:') ||
    lower.includes('[failed]') ||
    lower.includes('failed to start') ||
    lower.includes('dictator_liberated_bootstrap_failed') ||
    lower.includes('curl: (') ||
    lower.includes('[qemu]')
  ) {
    return 'error';
  }
  if (
    line.startsWith('[doctor]') ||
    line.startsWith('[download]') ||
    line.startsWith('[disk]') ||
    line.startsWith('[boot]') ||
    line.startsWith('[whisper]') ||
    line.startsWith('[desktop]') ||
    line.startsWith('[dictator-liberated-boot]')
  ) {
    return 'stage';
  }
  return 'normal';
}

export function WorkspaceSetupPill({
  active,
  paused = false,
  locale = 'en',
  installWhisper,
  error,
  failedAddon = null,
  completedAt,
  dismissed,
  vmPhase,
  provisioning,
  activeInstall,
  whisperInstalled,
  desktopInstalled = false,
  consoleLines = [],
  bootStageLabel = null,
  bootProgressPercent = null,
  onOpenComputer,
  onPause,
  onResume,
  onRetry,
  onRetryAddon,
  onDismiss,
}: WorkspaceSetupPillProps) {
  const tr = useMemo(() => createTranslator(locale), [locale]);
  const copyTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);
  const tOpt = (key: string, fallback: string): string => {
    const translated = (tr.t as (k: string) => string)(key);
    return translated === key ? fallback : translated;
  };

  const whisperInstalling =
    activeInstall?.addonId === 'whisper' &&
    (vmPhase === 'Ready' || vmPhase === 'InstallingPlugin');
  const desktopInstalling =
    activeInstall?.addonId === 'desktop' &&
    (vmPhase === 'Ready' || vmPhase === 'InstallingPlugin');
  const otherPluginInstalling =
    activeInstall !== null &&
    activeInstall.addonId !== 'whisper' &&
    activeInstall.addonId !== 'desktop' &&
    (vmPhase === 'Ready' || vmPhase === 'InstallingPlugin');
  const hasStandaloneFailedAddon = Boolean(failedAddon && !activeInstall);
  const isDone =
    !active &&
    !paused &&
    !provisioning.paused &&
    !provisioning.active &&
    !whisperInstalling &&
    !desktopInstalling &&
    !otherPluginInstalling &&
    error === null &&
    !hasStandaloneFailedAddon &&
    vmPhase !== 'Failed' &&
    completedAt !== null;
  const isPaused =
    !isDone &&
    error === null &&
    !hasStandaloneFailedAddon &&
    vmPhase !== 'Failed' &&
    Boolean(paused || provisioning.paused);
  const isWorking =
    !isPaused &&
    (active ||
      provisioning.active ||
      vmPhase === 'Provisioning' ||
      vmPhase === 'Starting' ||
      vmPhase === 'InstallingPlugin' ||
      whisperInstalling ||
      desktopInstalling ||
      otherPluginInstalling);
  const isError =
    !isWorking &&
    !isPaused &&
    (error !== null || vmPhase === 'Failed' || hasStandaloneFailedAddon);

  const [logsOpen, setLogsOpen] = useState(false);
  const [copiedLogs, setCopiedLogs] = useState(false);
  const [elapsedSecs, setElapsedSecs] = useState(0);
  const startedAtRef = useRef<number | null>(null);
  const logViewportRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!isError) {
      setLogsOpen(false);
    }
  }, [isError]);

  useEffect(() => {
    if (!isWorking) {
      startedAtRef.current = null;
      return undefined;
    }
    if (startedAtRef.current === null) {
      startedAtRef.current = Date.now();
      setElapsedSecs(0);
    }
    const timer = window.setInterval(() => {
      if (isWindowBackgrounded()) return;
      if (startedAtRef.current !== null) {
        setElapsedSecs(Math.max(0, Math.floor((Date.now() - startedAtRef.current) / 1000)));
      }
    }, 1000);
    return () => {
      window.clearInterval(timer);
    };
  }, [isWorking]);

  useEffect(() => {
    if (!logsOpen || !logViewportRef.current) return;
    const el = logViewportRef.current;
    el.scrollTop = el.scrollHeight;
  }, [logsOpen, consoleLines.length]);

  if (dismissed || (!isWorking && !isPaused && !isError && !isDone)) {
    return null;
  }

  const downloadStep = provisioning.steps.find((s) => s.id === 'download');
  const step1Done =
    vmPhase === 'Stopped' ||
    vmPhase === 'Starting' ||
    vmPhase === 'Ready' ||
    vmPhase === 'InstallingPlugin' ||
    downloadStep?.status === 'done' ||
    provisioning.currentStep > 2 ||
    provisioning.progressFraction >= 0.74;
  const step2Done =
    vmPhase === 'Stopped' ||
    vmPhase === 'Starting' ||
    vmPhase === 'Ready' ||
    vmPhase === 'InstallingPlugin' ||
    provisioning.progressFraction >= 0.96;
  const step3Done =
    vmPhase === 'Ready' || vmPhase === 'InstallingPlugin';
  const step4Done = whisperInstalled;

  const downloadPct =
    provisioning.progressFraction > 0
      ? Math.max(1, Math.min(99, Math.round((Math.min(0.74, provisioning.progressFraction) / 0.74) * 100)))
      : null;
  const preparePct =
    provisioning.progressFraction >= 0.74
      ? Math.max(
          1,
          Math.min(99, Math.round(((provisioning.progressFraction - 0.74) / 0.26) * 100)),
        )
      : null;
  const downloadDetail = extractDownloadSizeDetail(provisioning.currentLabel);

  const pausedStage = provisioning.pausedStage ?? null;
  const step1Status: StepStatus = step1Done
    ? 'done'
    : isError
      ? 'error'
      : isPaused
        ? 'paused'
        : isWorking
          ? 'active'
          : 'pending';
  const step2Status: StepStatus = step2Done
    ? 'done'
    : step1Done && isError
      ? 'error'
      : step1Done && isPaused
        ? 'paused'
        : step1Done && isWorking
          ? 'active'
          : 'pending';
  const step3Status: StepStatus = step3Done
    ? 'done'
    : step2Done && isError
      ? 'error'
      : step2Done && (isPaused && (pausedStage === 'starting' || vmPhase === 'Starting' || vmPhase === 'Stopped'))
        ? 'paused'
        : step2Done && isWorking
          ? 'active'
          : 'pending';
  const step4Status: StepStatus = step4Done
    ? 'done'
    : step3Done && isError
      ? 'error'
      : step3Done && isPaused && (pausedStage === 'installing-plugin' || installWhisper)
        ? 'paused'
        : step3Done && (whisperInstalling || (active && installWhisper))
          ? 'active'
          : 'pending';

  const whisperPct =
    whisperInstalling && activeInstall
      ? Math.max(1, Math.min(99, Math.round(activeInstall.progressPercent)))
      : null;

  const showDesktopStep =
    desktopInstalling ||
    (desktopInstalled && (active || isDone)) ||
    (hasStandaloneFailedAddon && failedAddon?.id === 'desktop');
  const desktopStepStatus: StepStatus = desktopInstalled
    ? 'done'
    : (step3Done && isError) || (hasStandaloneFailedAddon && failedAddon?.id === 'desktop')
      ? 'error'
      : step3Done && isPaused && desktopInstalling
        ? 'paused'
        : desktopInstalling
          ? 'active'
          : 'pending';
  const desktopPct =
    desktopInstalling && activeInstall
      ? Math.max(1, Math.min(99, Math.round(activeInstall.progressPercent)))
      : null;

  const otherPluginStepStatus: StepStatus = isError
    ? 'error'
    : isPaused
      ? 'paused'
      : 'active';
  const otherPluginPct =
    otherPluginInstalling && activeInstall
      ? Math.max(1, Math.min(99, Math.round(activeInstall.progressPercent)))
      : null;

  const isStandalonePluginInstall =
    !active &&
    !provisioning.active &&
    (vmPhase === 'Ready' || vmPhase === 'InstallingPlugin') &&
    (desktopInstalling || otherPluginInstalling);

  const liveBootPct =
    vmPhase === 'Starting' &&
    typeof bootProgressPercent === 'number' &&
    Number.isFinite(bootProgressPercent) &&
    bootProgressPercent > 0
      ? Math.max(1, Math.min(99, Math.round(bootProgressPercent)))
      : null;

  const latestConsoleLine =
    consoleLines.length > 0 ? consoleLines[consoleLines.length - 1] ?? null : null;

  const steps: readonly SetupStepRow[] = [
    {
      id: 'download',
      label: tOpt('workspacePill.stepDownload', 'Download Linux Workspace'),
      detail:
        step1Status === 'active' || step1Status === 'paused'
          ? (downloadDetail ?? (provisioning.currentLabel || null))
          : null,
      icon: <UpdatesDownloadIcon size={13} />,
      status: step1Status,
      percent: step1Status === 'active' || step1Status === 'paused' ? downloadPct : null,
    },
    {
      id: 'prepare',
      label: tOpt('workspacePill.stepDisk', 'Prepare Virtual Disk & Config'),
      detail:
        step2Status === 'active' || step2Status === 'paused'
          ? provisioning.currentLabel || null
          : null,
      icon: <HardDriveIcon size={13} />,
      status: step2Status,
      percent: step2Status === 'active' || step2Status === 'paused' ? preparePct : null,
    },
    {
      id: 'boot',
      label: tOpt('workspacePill.stepBootHermes', 'Boot Workspace & Start Hermes AI'),
      detail:
        step3Status === 'paused'
          ? tOpt('workspacePill.pausedHint', 'Setup paused — progress saved')
          : step3Status === 'active'
            ? bootStageLabel || latestConsoleLine
            : null,
      icon: <ComputerVmIcon size={13} />,
      status: step3Status,
      percent: step3Status === 'active' || step3Status === 'paused' ? liveBootPct : null,
    },
    ...(installWhisper
      ? ([
          {
            id: 'whisper',
            label: tOpt('workspacePill.stepWhisper', 'Install Whisper Voice Engine'),
            detail:
              step4Status === 'paused'
                ? tOpt('workspacePill.pausedHint', 'Setup paused — progress saved')
                : step4Status === 'active'
                  ? activeInstall?.stageName || latestConsoleLine
                  : null,
            icon: <MicIcon size={13} />,
            status: step4Status,
            percent: step4Status === 'active' || step4Status === 'paused' ? whisperPct : null,
          },
        ] satisfies readonly SetupStepRow[])
      : []),
    ...(showDesktopStep
      ? ([
          {
            id: 'desktop',
            label: tr.t('workspacePill.stepDesktop'),
            detail:
              desktopStepStatus === 'active' || desktopStepStatus === 'paused'
                ? activeInstall
                  ? `${activeInstall.stageName} (${activeInstall.stageIndex}/${activeInstall.stageTotal})`
                  : latestConsoleLine
                : null,
            icon: <ComputerVmIcon size={13} />,
            status: desktopStepStatus,
            percent:
              desktopStepStatus === 'active' || desktopStepStatus === 'paused' ? desktopPct : null,
          },
        ] satisfies readonly SetupStepRow[])
      : []),
    ...(otherPluginInstalling && activeInstall
      ? ([
          {
            id: activeInstall.addonId,
            label: activeInstall.addonName,
            detail: `${activeInstall.stageName} (${activeInstall.stageIndex}/${activeInstall.stageTotal})`,
            icon: <UpdatesDownloadIcon size={13} />,
            status: otherPluginStepStatus,
            percent: otherPluginPct,
          },
        ] satisfies readonly SetupStepRow[])
      : []),
    ...(hasStandaloneFailedAddon &&
    failedAddon &&
    failedAddon.id !== 'desktop' &&
    !(failedAddon.id === 'whisper' && installWhisper)
      ? ([
          {
            id: `failed-${failedAddon.id}`,
            label: failedAddon.name,
            detail: null,
            icon: <WarningTriangleIcon size={13} />,
            status: 'error',
            percent: null,
          },
        ] satisfies readonly SetupStepRow[])
      : []),
  ];

  const errorExplanation = isError
    ? describeDownloadFailure({
        component:
          vmPhase === 'Failed'
            ? 'workspace'
            : failedAddon
              ? resolveComponentKindFromAddonId(failedAddon.id)
              : 'workspace',
        componentName: failedAddon?.name,
        rawError:
          vmPhase === 'Failed'
            ? (error ?? provisioning.lastError ?? 'Workspace provisioning failed')
            : (failedAddon?.error ?? error ?? provisioning.lastError),
        locale,
        attemptCount: failedAddon?.attempts,
      })
    : null;

  const handleRetryAction = () => {
    if (vmPhase !== 'Failed' && failedAddon && onRetryAddon) {
      onRetryAddon(failedAddon.id);
      return;
    }
    onRetry();
  };

  let overallPercent: number | null = null;
  if (isDone) {
    overallPercent = 100;
  } else if ((desktopInstalling || otherPluginInstalling) && activeInstall) {
    overallPercent = Math.max(1, Math.min(99, Math.round(activeInstall.progressPercent)));
  } else if (whisperInstalling || (isPaused && pausedStage === 'installing-plugin')) {
    const pct = activeInstall?.progressPercent ?? 0;
    overallPercent = Math.max(
      70,
      Math.min(99, Math.round(70 + (pct / 100) * 30)),
    );
  } else if (vmPhase === 'Ready' && (active || isPaused) && installWhisper) {
    overallPercent = 70;
  } else if (
    vmPhase === 'Starting' ||
    ((active || isPaused) && vmPhase === 'Stopped') ||
    (isPaused && pausedStage === 'starting')
  ) {
    const bootFraction = (liveBootPct ?? 10) / 100;
    overallPercent = installWhisper
      ? Math.max(56, Math.min(69, Math.round(56 + bootFraction * 14)))
      : Math.max(75, Math.min(99, Math.round(75 + bootFraction * 24)));
  } else if (provisioning.active || isPaused || vmPhase === 'Provisioning') {
    if (provisioning.progressFraction > 0) {
      const weight = installWhisper ? 56 : 75;
      overallPercent = Math.max(1, Math.min(weight, Math.round(provisioning.progressFraction * weight)));
    } else {
      overallPercent = null;
    }
  }

  const activeStep = steps.find((s) => s.status === 'active' || s.status === 'paused') ?? steps[0];
  const summaryLabel = isDone
    ? tOpt('oobe.computer.workspaceReady', 'Workspace Ready')
    : isPaused
      ? tOpt('workspacePill.pausedHint', 'Setup paused — progress saved')
      : isError && errorExplanation
        ? `${errorExplanation.title} · ${errorExplanation.reasonBadge}`
        : isError
          ? tOpt('workspacePill.failedRetry', 'Setup failed — Retry')
          : activeStep?.label ?? 'Setting up workspace…';

  const toneClass = isDone
    ? 'is-ready'
    : isPaused
      ? 'is-paused'
      : isError
        ? 'is-error'
        : 'is-active';

  const handleCopyLogs = () => {
    const text = consoleLines.join('\n');
    if (!text) return;
    if (typeof navigator !== 'undefined' && typeof navigator.clipboard.writeText === 'function') {
      void navigator.clipboard.writeText(text).catch(() => undefined);
    }
    setCopiedLogs(true);
    if (copyTimerRef.current !== null) {
      window.clearTimeout(copyTimerRef.current);
    }
    copyTimerRef.current = window.setTimeout(() => {
      copyTimerRef.current = null;
      setCopiedLogs(false);
    }, 1800);
  };

  return (
    <div
      className={['sen-workspace-pill-dock', logsOpen ? 'is-logs-open' : ''].filter(Boolean).join(' ')}
      data-testid="workspace-setup-pill-dock"
    >
      <div
        className={['sen-workspace-pill', toneClass, logsOpen ? 'is-logs-open' : '']
          .filter(Boolean)
          .join(' ')}
        data-testid="workspace-setup-pill"
        role="region"
        aria-label="Workspace setup progress"
      >
        <div className="sen-workspace-pill-expand">
          <div className="sen-workspace-pill-expand-inner">
            <div className="sen-workspace-pill-panel">
              <div className="sen-workspace-pill-panel-head">
                <span className="sen-workspace-pill-panel-title">
                  {isDone
                    ? tOpt('oobe.computer.workspaceReady', 'Workspace Ready')
                    : isPaused
                      ? tOpt('workspacePill.pausedBadge', 'Paused')
                      : isError && errorExplanation
                      ? errorExplanation.title
                      : isError
                        ? tOpt('workspacePill.failedRetry', 'Setup failed — Retry')
                        : isStandalonePluginInstall && desktopInstalling
                          ? locale === 'ru'
                            ? 'Установка рабочего стола'
                            : 'Virtual Desktop Setup'
                          : isStandalonePluginInstall && otherPluginInstalling && activeInstall
                            ? activeInstall.addonName
                            : 'Workspace Setup'}
                </span>
                <span className="sen-workspace-pill-head-meta">
                  {isPaused ? (
                    <span className="sen-workspace-pill-badge is-paused" data-testid="workspace-pill-paused-badge">
                      {tOpt('workspacePill.pausedBadge', 'Paused')}
                    </span>
                  ) : null}
                  {isWorking && elapsedSecs > 0 ? (
                    <span className="sen-workspace-pill-elapsed">{formatElapsed(elapsedSecs)}</span>
                  ) : null}
                  {overallPercent !== null ? (
                    <span className="sen-workspace-pill-pct">{overallPercent}%</span>
                  ) : null}
                </span>
              </div>

              {isError && errorExplanation ? (
                <div
                  className="sen-workspace-pill-error"
                  role="alert"
                  data-testid="workspace-pill-error-detail"
                >
                  <div style={{ fontWeight: 600, marginBottom: 4 }}>
                    {errorExplanation.statusBadge} · {errorExplanation.reasonBadge}
                  </div>
                  <div style={{ marginBottom: 4 }}>{errorExplanation.summary}</div>
                  {errorExplanation.hints.length > 0 ? (
                    <ul style={{ margin: '4px 0 0', paddingInlineStart: 16 }}>
                      {errorExplanation.hints.map((hint, idx) => (
                        <li key={`${idx}-${hint.slice(0, 16)}`}>{hint}</li>
                      ))}
                    </ul>
                  ) : null}
                </div>
              ) : null}

              <div className="sen-workspace-pill-steps">
                {steps.map((step) => (
                  <div
                    key={step.id}
                    className={['sen-workspace-pill-step', `is-${step.status}`].join(' ')}
                  >
                    <span className="sen-workspace-pill-step-lead">
                      <span className="sen-workspace-pill-step-icon" aria-hidden="true">
                        {step.icon}
                      </span>
                      <span className="sen-workspace-pill-step-text">
                        <span className="sen-workspace-pill-step-label">{step.label}</span>
                        {step.detail ? (
                          <span className="sen-workspace-pill-step-detail">{step.detail}</span>
                        ) : null}
                      </span>
                    </span>
                    <span className="sen-workspace-pill-step-state">
                      {step.status === 'done' ? (
                        <CheckIcon size={13} />
                      ) : step.status === 'error' ? (
                        <WarningTriangleIcon size={13} />
                      ) : step.status === 'active' || step.status === 'paused' ? (
                        <span className="sen-workspace-pill-step-progress">
                          <span className="sen-workspace-pill-mini-bar" aria-hidden="true">
                            {step.percent !== null && step.percent !== undefined ? (
                              <span
                                className={['sen-workspace-pill-mini-fill', toneClass].join(' ')}
                                style={{
                                  transform: `scaleX(${Math.max(0.04, Math.min(1, step.percent / 100))})`,
                                }}
                              />
                            ) : step.status === 'paused' ? (
                              <span
                                className={['sen-workspace-pill-mini-fill', toneClass].join(' ')}
                                style={{ transform: 'scaleX(0.35)' }}
                              />
                            ) : (
                              <span className="sen-workspace-pill-indeterminate" />
                            )}
                          </span>
                          <span className="sen-workspace-pill-step-pct">
                            {step.status === 'paused'
                              ? tOpt('workspacePill.pausedBadge', 'Paused')
                              : step.percent !== null && step.percent !== undefined
                                ? `${step.percent}%`
                                : '…'}
                          </span>
                        </span>
                      ) : (
                        <span className="sen-workspace-pill-step-pending-dot" aria-hidden="true" />
                      )}
                    </span>
                  </div>
                ))}
              </div>

              {logsOpen ? (
                <div className="sen-workspace-pill-logs-wrap">
                  <div className="sen-workspace-pill-logs-head">
                    <span>
                      {locale === 'ru'
                        ? `Логи установки (${consoleLines.length})`
                        : `Live Setup Logs (${consoleLines.length})`}
                    </span>
                    <button
                      type="button"
                      className="sen-btn sen-btn--xs sen-btn--ghost"
                      disabled={consoleLines.length === 0}
                      onClick={handleCopyLogs}
                    >
                      {copiedLogs
                        ? locale === 'ru'
                          ? 'Скопировано'
                          : 'Copied'
                        : locale === 'ru'
                          ? 'Копировать'
                          : 'Copy'}
                    </button>
                  </div>
                  <div
                    ref={logViewportRef}
                    className="sen-workspace-pill-logs"
                    data-testid="workspace-pill-logs"
                  >
                    {consoleLines.length === 0 ? (
                      <div className="sen-workspace-pill-log-line is-muted">
                        Waiting for stage logs…
                      </div>
                    ) : (
                      consoleLines.slice(-120).map((line, idx) => {
                        const kind = classifyLogLine(line);
                        return (
                          <div
                            key={`${idx}-${line.slice(0, 24)}`}
                            className={['sen-workspace-pill-log-line', `is-${kind}`].join(' ')}
                          >
                            {line}
                          </div>
                        );
                      })
                    )}
                  </div>
                </div>
              ) : null}

              <div className="sen-workspace-pill-actions">
                <div className="sen-workspace-pill-actions-left">
                  <button
                    type="button"
                    className="sen-btn sen-btn--sm"
                    data-testid="workspace-pill-open-computer"
                    onClick={onOpenComputer}
                  >
                    <ComputerVmIcon size={14} />
                    <span>{tOpt('workspacePill.openComputer', 'Open Computer')}</span>
                  </button>
                  <button
                    type="button"
                    className={['sen-btn sen-btn--sm', logsOpen ? 'sen-btn--primary' : 'sen-btn--ghost']
                      .join(' ')}
                    data-testid="workspace-pill-toggle-logs"
                    aria-expanded={logsOpen}
                    onClick={() => {
                      setLogsOpen((v) => !v);
                    }}
                  >
                    <span>
                      {logsOpen
                        ? locale === 'ru'
                          ? 'Скрыть логи'
                          : 'Hide Logs'
                        : locale === 'ru'
                          ? `Логи (${consoleLines.length})`
                          : `Logs (${consoleLines.length})`}
                    </span>
                  </button>
                </div>
                <div className="sen-workspace-pill-actions-right">
                  {isWorking && onPause ? (
                    <button
                      type="button"
                      className="sen-btn sen-btn--sm"
                      data-testid="workspace-pill-pause-btn"
                      onClick={onPause}
                    >
                      <StopSquareIcon size={13} />
                      <span>{tOpt('workspacePill.pause', 'Pause')}</span>
                    </button>
                  ) : null}
                  {isPaused && onResume ? (
                    <button
                      type="button"
                      className="sen-btn sen-btn--sm sen-btn--primary"
                      data-testid="workspace-pill-panel-resume-btn"
                      onClick={onResume}
                    >
                      <PlayIcon size={13} />
                      <span>{tOpt('workspacePill.resume', 'Resume')}</span>
                    </button>
                  ) : null}
                  {isError ? (
                    <button
                      type="button"
                      className="sen-btn sen-btn--sm sen-btn--primary"
                      data-testid="workspace-pill-retry"
                      onClick={handleRetryAction}
                    >
                      <RefreshIcon size={13} />
                      <span>{errorExplanation?.retryLabel ?? tr.t('common.retry')}</span>
                    </button>
                  ) : null}
                  {isDone || isError ? (
                    <button
                      type="button"
                      className="sen-btn sen-btn--sm sen-btn--ghost"
                      aria-label={tr.t('overlays.dismissNotification')}
                      data-testid="workspace-pill-dismiss"
                      onClick={onDismiss}
                    >
                      <CloseXIcon size={13} />
                    </button>
                  ) : null}
                </div>
              </div>
            </div>
          </div>
        </div>

        <div className="sen-workspace-pill-summary" tabIndex={0}>
          <span className="sen-workspace-pill-summary-lead">
            <span className="sen-workspace-pill-icon" aria-hidden="true">
              <ComputerVmIcon size={15} />
              <span className={['sen-workspace-pill-dot', toneClass].join(' ')} />
            </span>
            <span className="sen-workspace-pill-label">{summaryLabel}</span>
          </span>

          <span className="sen-workspace-pill-summary-end">
            {isPaused && onResume ? (
              <button
                type="button"
                className="sen-workspace-pill-inline-btn is-resume"
                data-testid="workspace-pill-resume-btn"
                onClick={(e) => {
                  e.stopPropagation();
                  onResume();
                }}
              >
                <PlayIcon size={11} />
                <span>{tOpt('workspacePill.resume', 'Resume')}</span>
              </button>
            ) : null}
            {isError ? (
              <button
                type="button"
                className="sen-workspace-pill-inline-btn is-resume"
                data-testid="workspace-pill-inline-retry-btn"
                onClick={(e) => {
                  e.stopPropagation();
                  handleRetryAction();
                }}
              >
                <RefreshIcon size={11} />
                <span>{errorExplanation?.retryLabel ?? tr.t('common.retry')}</span>
              </button>
            ) : null}
            {isDone ? (
              <span className="sen-workspace-pill-badge is-ready">
                <CheckIcon size={12} />
              </span>
            ) : isError ? (
              <span className="sen-workspace-pill-badge is-error">
                <WarningTriangleIcon size={12} />
              </span>
            ) : isPaused ? (
              <span className="sen-workspace-pill-badge is-paused">
                {overallPercent !== null ? `${overallPercent}%` : tOpt('workspacePill.pausedBadge', 'Paused')}
              </span>
            ) : (
              <span className="sen-workspace-pill-step-progress">
                <span className="sen-workspace-pill-mini-bar is-compact" aria-hidden="true">
                  {overallPercent !== null ? (
                    <span
                      className={['sen-workspace-pill-mini-fill', toneClass].join(' ')}
                      style={{
                        transform: `scaleX(${Math.max(0.04, Math.min(1, overallPercent / 100))})`,
                      }}
                    />
                  ) : (
                    <span className="sen-workspace-pill-indeterminate" />
                  )}
                </span>
                <span className="sen-workspace-pill-badge">
                  {overallPercent !== null ? `${overallPercent}%` : '…'}
                </span>
              </span>
            )}
          </span>
        </div>
      </div>
    </div>
  );
}
