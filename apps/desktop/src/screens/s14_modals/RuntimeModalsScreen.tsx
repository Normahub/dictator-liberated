import { useMemo, useState } from 'react';
import { createTranslator } from '@dictator-liberated/i18n';
import {
  SCREEN_STATE_INVENTORY,
  useBridge,
  type AnyScreenStateId,
  type ModalsStateId,
  type ScreenId,
  type SetupLabScenarioId,
} from '../../bridge';
import {
  ActivityIcon,
  Badge,
  BellIcon,
  Button,
  Card,
  ConfirmDialog,
  CopyIcon,
  ExternalLinkIcon,
  ModalLayersIcon,
  ModalSheet,
  ProviderIcon,
  SearchablePicker,
  SectionHeader,
  SegmentedControl,
  SelectMenu,
  DictatorLiberatedCrestIcon,
  SlidersIcon,
  TerminalIcon,
  type SearchablePickerItem,
  type SelectMenuOption,
} from '../../components/ui';
import { useMotion } from '../../theme';
import '../s09_s15_styles.css';

export interface RuntimeModalsScreenProps {
  readonly stateOverride?: ModalsStateId;
  readonly highlightedSetting?: string;
  readonly onNavigateScreen?: (screen: ScreenId, state?: AnyScreenStateId) => void;
}

const MODAL_STATES = SCREEN_STATE_INVENTORY['screen-modals'];

const STATE_LABELS: Record<ModalsStateId, string> = {
  'host-confirm': 'Host Confirm',
  'dual-channel': 'Dual-Channel',
  'searchable-picker': 'Picker',
  'setup-lab': 'Setup Lab & Doctor',
  'cli-oauth-progress': 'CLI OAuth',
  'unsaved-restart': 'Reset Confirm',
  'about-modal': 'About',
};

const SCENARIO_OPTIONS: readonly SelectMenuOption<SetupLabScenarioId>[] = [
  { value: 'ready-healthy', label: 'Ready & Healthy' },
  { value: 'fresh-unpaired', label: 'Fresh Unpaired' },
  { value: 'pairing-waiting', label: 'Pairing Waiting' },
  { value: 'model-signed-out', label: 'Model Signed Out' },
  { value: 'provisioning-golden', label: 'Provisioning (Golden 64%)' },
  { value: 'tamper-detected', label: 'Tamper Seal Detected' },
  { value: 'vm-boot-failed', label: 'VM Boot Failed' },
];

const LONG_PAYLOAD_SUFFIX =
  '\nrequest_digest=sha256:9f2a4c81e01b77d48c3e1092a17f5540c83b12d9e410772a\n' +
  'headers={"Accept":"text/html","User-Agent":"Dictator-Host-Link/2.4","X-Policy-Rev":"42"}\n' +
  'verification=SingleWinnerLock(12h) + PostApprovalConnectionTimestampCheck + SSRFPreDnsCheck\n' +
  'audit_trail=~/.local/share/dictator-liberated/activity.log (mode 0600, max 5 MiB rotation)';

export function RuntimeModalsScreen({ stateOverride }: RuntimeModalsScreenProps) {
  const { snapshot, runAction, pushToast } = useBridge();
  const { reducedMotion } = useMotion();
  const tr = useMemo(() => createTranslator(snapshot.locale), [snapshot.locale]);

  const activeState: ModalsStateId = stateOverride ?? snapshot.activeStates['screen-modals'];
  const confirmReq = snapshot.activeConfirmation;
  const cliOAuth = snapshot.cliOAuth;

  const isDebugStateBarVisible =
    import.meta.env.DEV &&
    typeof window !== 'undefined' &&
    new URLSearchParams(window.location.search).get('debug') === '1';

  const [selectedPickerModel, setSelectedPickerModel] = useState(snapshot.models.primaryModelId);
  const [cliProvider, setCliProvider] = useState<'GitHub CLI' | 'Fly.io' | 'Railway'>('GitHub CLI');
  const [cliCancelled, setCliCancelled] = useState(false);

  const handleActionError = (err: unknown) => {
    pushToast({
      id: `modals-err-${Date.now()}`,
      text: err instanceof Error ? err.message : String(err),
      tone: 'error',
    });
  };

  const switchState = (next: ModalsStateId) => {
    void runAction((b) => b.setScreenState('screen-modals', next)).catch(handleActionError);
  };

  const pickerItems: readonly SearchablePickerItem[] = useMemo(
    () =>
      snapshot.models.availableModels.map((m) => ({
        id: m.id,
        label: m.displayName,
        keywords: `${m.providerLabel} ${m.tier} ${m.id}`,
        badge: m.tier.toUpperCase(),
      })),
    [snapshot.models.availableModels],
  );

  const doctorLocalizedTitles: readonly string[] = useMemo(
    () => [
      tr.t('modals.doctor.cat1'),
      tr.t('modals.doctor.cat2'),
      tr.t('modals.doctor.cat3'),
      tr.t('modals.doctor.cat4'),
      tr.t('modals.doctor.cat5'),
      tr.t('modals.doctor.cat6'),
      tr.t('modals.doctor.cat7'),
      tr.t('modals.doctor.cat8'),
      tr.t('modals.doctor.cat9'),
      tr.t('modals.doctor.cat10'),
      tr.t('modals.doctor.cat11'),
      tr.t('modals.doctor.cat12'),
      tr.t('modals.doctor.cat13'),
      tr.t('modals.doctor.cat14'),
    ],
    [tr],
  );

  const cliCodeMap: Record<'GitHub CLI' | 'Fly.io' | 'Railway', { code: string; url: string }> = {
    'GitHub CLI': { code: cliOAuth.oneTimeCode, url: cliOAuth.verificationUrl },
    'Fly.io': { code: 'FLY9-44TR', url: 'https://fly.io/app/auth/cli' },
    Railway: { code: 'RLW2-88QP', url: 'https://railway.app/cli-login' },
  };
  const activeCliInfo = cliCodeMap[cliProvider];

  return (
    <div
      className="sen-screen-root motion-panel"
      data-layer="Screen_RuntimeModals"
      data-screen="screen-modals"
      data-state={activeState}
      data-reduced-motion={reducedMotion ? 'true' : 'false'}
      dir={tr.direction}
    >
      {isDebugStateBarVisible ? (
        <div className="sen-screen-statebar">
          <span className="sen-screen-statebar-title">
            <ModalLayersIcon size={15} />
            <span>{tr.t('nav.screen.modals')}</span>
          </span>
          <div className="sen-state-pills" role="group" aria-label="Runtime modal states">
            {MODAL_STATES.map((st) => (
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

      <div className="sen-modal-stage">
        {/* State: host-confirm */}
        {activeState === 'host-confirm' ? (
          <div className="sen-stack" style={{ width: '100%', maxWidth: 540 }} data-state="host-confirm">
            <ConfirmDialog
              open
              inline
              title={confirmReq.title}
              toolLabel={confirmReq.toolLabel}
              callerOrigin={confirmReq.callerOrigin}
              detailBody={`${confirmReq.detailBody}${LONG_PAYLOAD_SUFFIX}`}
              allowRemember={confirmReq.allowRememberCheckbox}
              approveLabel={tr.t('modals.confirm.approveNoReturn')}
              declineLabel={tr.t('modals.confirm.declineEsc')}
              data-testid="runtime-host-confirm-dialog"
              onApprove={(remember) => {
                void runAction((b) => b.resolveConfirmation('desktop', 'approved', remember)).catch(
                  handleActionError,
                );
              }}
              onDecline={() => {
                void runAction((b) => b.resolveConfirmation('desktop', 'declined')).catch(
                  handleActionError,
                );
              }}
            />
          </div>
        ) : null}

        {/* State: dual-channel */}
        {activeState === 'dual-channel' ? (
          <div className="sen-stack" style={{ width: '100%', maxWidth: 760 }} data-state="dual-channel">
            <Card>
              <SectionHeader
                icon={<ModalLayersIcon size={16} />}
                title={tr.t('modals.dual.title')}
                subtitle="Approve or decline on either channel to complete the request."
                actions={
                  <div style={{ display: 'inline-flex', gap: 8, alignItems: 'center' }}>
                    <Badge
                      tone={
                        confirmReq.winnerOutcome === 'pending'
                          ? 'primary'
                          : confirmReq.winnerOutcome === 'approved'
                            ? 'healthy'
                            : 'warning'
                      }
                      mono
                      data-testid="dual-channel-outcome-badge"
                    >
                      {confirmReq.botWinnerState.toUpperCase()} · {confirmReq.winnerOutcome.toUpperCase()}
                    </Badge>
                    <Button
                      size="sm"
                      data-testid="dual-channel-reset-btn"
                      onClick={() => {
                        void runAction((b) => b.resetConfirmationRace()).catch(handleActionError);
                      }}
                    >
                      {tr.t('modals.dual.resetRace')}
                    </Button>
                  </div>
                }
              />
            </Card>

            <div className="sen-grid-2">
              <Card
                variant={confirmReq.botWinnerState === 'desktop-won' ? 'alert' : 'default'}
                data-layer="DualChannel_DesktopAlert"
              >
                <SectionHeader
                  icon={<BellIcon size={16} />}
                  title={tr.t('modals.dual.desktopTitle')}
                  actions={
                    <Badge
                      tone={
                        confirmReq.botWinnerState === 'desktop-won'
                          ? 'healthy'
                          : confirmReq.botWinnerState === 'bot-won'
                            ? 'neutral'
                            : 'primary'
                      }
                      data-testid="dual-desktop-badge"
                    >
                      {confirmReq.botWinnerState === 'desktop-won'
                        ? 'WON LOCK'
                        : confirmReq.botWinnerState === 'bot-won'
                          ? 'DISMISSED'
                          : 'ACTIVE'}
                    </Badge>
                  }
                />
                <div style={{ fontSize: 12.5, color: 'var(--text-secondary)' }}>
                  {confirmReq.toolLabel} · {confirmReq.callerOrigin}
                </div>
                <div style={{ display: 'flex', gap: 8 }}>
                  <Button
                    size="sm"
                    disabled={confirmReq.winnerOutcome !== 'pending'}
                    data-testid="dual-desktop-decline-btn"
                    onClick={() => {
                      void runAction((b) => b.resolveConfirmation('desktop', 'declined')).catch(
                        handleActionError,
                      );
                    }}
                  >
                    {tr.t('common.decline')} (Esc)
                  </Button>
                  <Button
                    size="sm"
                    variant="primary"
                    disabled={confirmReq.winnerOutcome !== 'pending'}
                    data-testid="dual-desktop-approve-btn"
                    onClick={() => {
                      void runAction((b) => b.resolveConfirmation('desktop', 'approved')).catch(
                        handleActionError,
                      );
                    }}
                  >
                    {tr.t('common.approve')}
                  </Button>
                </div>
              </Card>

              <Card
                variant={confirmReq.botWinnerState === 'bot-won' ? 'alert' : 'default'}
                data-layer="DualChannel_RemoteBotCard"
              >
                <SectionHeader
                  icon={<ProviderIcon provider="telegram" size={16} />}
                  title={tr.t('modals.dual.botTitle')}
                  actions={
                    <Badge
                      tone={
                        confirmReq.botWinnerState === 'bot-won'
                          ? 'healthy'
                          : confirmReq.botWinnerState === 'desktop-won'
                            ? 'neutral'
                            : 'primary'
                      }
                      data-testid="dual-bot-badge"
                    >
                      {confirmReq.botWinnerState === 'bot-won'
                        ? 'WON LOCK'
                        : confirmReq.botWinnerState === 'desktop-won'
                          ? 'DISMISSED'
                          : 'ACTIVE'}
                    </Badge>
                  }
                />
                <div style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
                  Request code:{' '}
                  <bdi dir="ltr" className="sen-badge sen-badge--mono">
                    {confirmReq.botTokenHex}
                  </bdi>
                </div>
                <div style={{ display: 'flex', gap: 8 }}>
                  <Button
                    size="sm"
                    disabled={confirmReq.winnerOutcome !== 'pending'}
                    data-testid="dual-bot-decline-btn"
                    onClick={() => {
                      void runAction((b) => b.resolveConfirmation('bot', 'declined')).catch(
                        handleActionError,
                      );
                    }}
                  >
                    {tr.t('common.decline')}
                  </Button>
                  <Button
                    size="sm"
                    variant="primary"
                    disabled={confirmReq.winnerOutcome !== 'pending'}
                    data-testid="dual-bot-approve-btn"
                    onClick={() => {
                      void runAction((b) => b.resolveConfirmation('bot', 'approved')).catch(
                        handleActionError,
                      );
                    }}
                  >
                    {tr.t('common.approve')}
                  </Button>
                </div>
              </Card>
            </div>
          </div>
        ) : null}

        {/* State: searchable-picker */}
        {activeState === 'searchable-picker' ? (
          <div className="sen-stack" style={{ width: '100%', maxWidth: 520 }} data-state="searchable-picker">
            <SearchablePicker
              open
              inline
              title={tr.t('modals.picker.title')}
              placeholder={tr.t('modals.picker.placeholder')}
              items={pickerItems}
              selectedId={selectedPickerModel}
              data-testid="runtime-searchable-picker"
              onSelect={(id) => {
                setSelectedPickerModel(id);
                void runAction((b) => b.setModelConfig({ primaryModelId: id })).catch(
                  handleActionError,
                );
              }}
              onClose={() => {
                switchState('host-confirm');
              }}
            />
          </div>
        ) : null}

        {/* State: setup-lab */}
        {activeState === 'setup-lab' ? (
          <div className="sen-stack" style={{ width: '100%', maxWidth: 780 }} data-state="setup-lab">
            <Card data-layer="SetupSimulationLab">
              <SectionHeader
                icon={<SlidersIcon size={16} />}
                title={tr.t('modals.setupLab.title')}
                actions={
                  <SegmentedControl
                    ariaLabel="Simulation speed"
                    value={String(snapshot.setupLabSpeed) as '1' | '5' | '20'}
                    onChange={(val) => {
                      void runAction((b) => b.setSetupLabSpeed(Number(val) as 1 | 5 | 20)).catch(
                        handleActionError,
                      );
                    }}
                    options={[
                      { value: '1', label: '1x' },
                      { value: '5', label: '5x' },
                      { value: '20', label: '20x' },
                    ]}
                  />
                }
              />
              <div style={{ display: 'flex', flexWrap: 'wrap', alignItems: 'center', gap: 10 }}>
                <span style={{ fontSize: 12.5, fontWeight: 600 }}>Scenario:</span>
                <SelectMenu
                  ariaLabel="Setup Lab Scenario"
                  value={snapshot.setupLabScenario}
                  options={SCENARIO_OPTIONS}
                  data-testid="setup-lab-scenario-select"
                  onChange={(scenario) => {
                    void runAction((b) => b.setSetupLabScenario(scenario)).catch(handleActionError);
                  }}
                />
              </div>
            </Card>

            <Card data-layer="SetupDoctor14Categories">
              <SectionHeader
                icon={<ActivityIcon size={16} />}
                title={tr.t('modals.doctor.title')}
                actions={<Badge>DIAGNOSTIC CHECKS</Badge>}
              />
              <div className="sen-table-wrap">
                <table className="sen-table" data-testid="setup-doctor-14-table">
                  <thead>
                    <tr>
                      <th>{tr.t('modals.doctor.colCategory')}</th>
                      <th>{tr.t('modals.doctor.colStatus')}</th>
                      <th>{tr.t('modals.doctor.colNextAction')}</th>
                    </tr>
                  </thead>
                  <tbody>
                    {snapshot.setupDoctor.map((cat, idx) => (
                      <tr key={cat.index} data-doctor-category={cat.index}>
                        <td>{doctorLocalizedTitles[idx] ?? `${cat.index}. ${cat.title}`}</td>
                        <td>
                          <Badge
                            tone={
                              cat.status === 'done'
                                ? 'healthy'
                                : cat.status === 'needs-human'
                                  ? 'warning'
                                  : cat.status === 'in-progress'
                                    ? 'primary'
                                    : 'neutral'
                            }
                          >
                            {cat.status.toUpperCase()}
                          </Badge>
                        </td>
                        <td>{cat.detail}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            </Card>
          </div>
        ) : null}

        {/* State: cli-oauth-progress */}
        {activeState === 'cli-oauth-progress' ? (
          <div className="sen-stack" style={{ width: '100%', maxWidth: 520 }} data-state="cli-oauth-progress">
            <Card data-layer="CliOAuthProgressSheet">
              <SectionHeader
                icon={<TerminalIcon size={16} />}
                title={tr.t('modals.cliOauth.title')}
                subtitle="Enter this one-time code in your browser to complete sign-in."
                actions={<Badge mono>WAITING</Badge>}
              />
              <SegmentedControl
                ariaLabel="Guest CLI OAuth Provider"
                value={cliProvider}
                onChange={(val) => {
                  setCliProvider(val);
                  setCliCancelled(false);
                }}
                options={[
                  { value: 'GitHub CLI', label: 'GitHub' },
                  { value: 'Fly.io', label: 'Fly.io' },
                  { value: 'Railway', label: 'Railway' },
                ]}
              />
              <div className="sen-pairing-code-box">
                <div>
                  <div style={{ fontSize: 11.5, color: 'var(--text-secondary)' }}>
                    {cliProvider} one-time code
                  </div>
                  <bdi dir="ltr" className="sen-pairing-code-value" data-testid="cli-oauth-code">
                    {activeCliInfo.code}
                  </bdi>
                </div>
                <Button
                  size="sm"
                  icon={<CopyIcon size={13} />}
                  onClick={() => {
                    const clip =
                      typeof navigator !== 'undefined'
                        ? (navigator.clipboard as Clipboard | undefined)
                        : undefined;
                    if (clip) {
                      void clip.writeText(activeCliInfo.code).catch(() => undefined);
                    }
                    pushToast({
                      id: `cli-copy-${Date.now()}`,
                      text: `Copied ${cliProvider} code ${activeCliInfo.code}`,
                      tone: 'success',
                    });
                  }}
                >
                  {tr.t('common.copy')}
                </Button>
              </div>
              <div
                style={{
                  display: 'flex',
                  justifyContent: 'space-between',
                  alignItems: 'center',
                  gap: 8,
                  flexWrap: 'wrap',
                }}
              >
                <bdi dir="ltr" style={{ fontSize: 12, fontFamily: 'var(--font-mono)' }}>
                  {activeCliInfo.url}
                </bdi>
                <div style={{ display: 'inline-flex', gap: 8 }}>
                  <Button
                    size="sm"
                    variant="primary"
                    icon={<ExternalLinkIcon size={13} />}
                    onClick={() => {
                      void runAction(async (b) => {
                        await b.openExternalUrl(activeCliInfo.url);
                        return b.getSnapshot();
                      }).catch(handleActionError);
                    }}
                  >
                    {tr.t('modals.cliOauth.openBrowser')}
                  </Button>
                  <Button
                    size="sm"
                    onClick={() => {
                      void runAction((b) => b.cancelOAuth())
                        .then(() => {
                          setCliCancelled(true);
                          pushToast({
                            id: `cli-cancel-${Date.now()}`,
                            text: `Cancelled ${cliProvider} login`,
                            tone: 'warning',
                          });
                        })
                        .catch(handleActionError);
                    }}
                  >
                    {tr.t('modals.cliOauth.cancelLogin')}
                  </Button>
                </div>
              </div>
              {cliCancelled ? (
                <div style={{ fontSize: 12, color: 'var(--accent-warning)' }}>
                  Late cancellation executed CLI logout inside guest VM.
                </div>
              ) : null}
            </Card>
          </div>
        ) : null}

        {/* State: unsaved-restart */}
        {activeState === 'unsaved-restart' ? (
          <div className="sen-stack" style={{ width: '100%', maxWidth: 500 }} data-state="unsaved-restart">
            <ConfirmDialog
              open
              inline
              destructive
              allowRemember={false}
              title={tr.t('modals.resetDisk.title')}
              toolLabel="VM Storage Lifecycle"
              callerOrigin="Host Settings"
              detailBody={tr.t('modals.resetDisk.desc')}
              approveLabel={tr.t('modals.resetDisk.confirmBtn')}
              declineLabel={tr.t('common.cancel')}
              data-testid="destructive-reset-confirm-dialog"
              onDecline={() => {
                switchState('host-confirm');
              }}
              onApprove={() => {
                void runAction((b) => b.resetVmDisk()).catch(handleActionError);
              }}
            />
          </div>
        ) : null}

        {/* State: about-modal */}
        {activeState === 'about-modal' ? (
          <div className="sen-stack" style={{ width: '100%', maxWidth: 460 }} data-state="about-modal">
            <ModalSheet
              open
              inline
              title={tr.t('modals.about.title')}
              data-testid="about-modal-sheet"
              onClose={() => {
                switchState('host-confirm');
              }}
              footer={
                <div style={{ display: 'flex', justifyContent: 'space-between', width: '100%', gap: 8 }}>
                  <Button
                    size="sm"
                    variant="primary"
                    icon={<CopyIcon size={13} />}
                    data-testid="about-modal-copy-btn"
                    onClick={() => {
                      const summary = `Dictator ${snapshot.updates.appVersion} (${snapshot.updates.appBuild}) · ${snapshot.updates.gitCommit} · ${snapshot.updates.hostOsLabel}`;
                      const clip =
                        typeof navigator !== 'undefined'
                          ? (navigator.clipboard as Clipboard | undefined)
                          : undefined;
                      if (clip) {
                        void clip.writeText(summary).catch(() => undefined);
                      }
                      pushToast({
                        id: `about-copy-${Date.now()}`,
                        text: tr.t('common.copied'),
                        tone: 'success',
                      });
                    }}
                  >
                    {tr.t('modals.about.copySummary')}
                  </Button>
                  <Button
                    size="sm"
                    onClick={() => {
                      switchState('host-confirm');
                    }}
                  >
                    {tr.t('common.close')}
                  </Button>
                </div>
              }
            >
              <div style={{ display: 'flex', alignItems: 'center', gap: 12 }}>
                <span className="sen-screen-emblem">
                  <DictatorLiberatedCrestIcon size={22} />
                </span>
                <div>
                  <div style={{ fontSize: 14, fontWeight: 650 }}>{tr.t('app.title')}</div>
                  <div style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
                    <bdi dir="ltr">
                      Version {snapshot.updates.appVersion} (Build {snapshot.updates.appBuild}) ·
                      Commit {snapshot.updates.gitCommit} · {snapshot.updates.buildDate}
                    </bdi>
                  </div>
                </div>
              </div>
              <div className="sen-mono-block">
                <bdi dir="ltr">
                  Host OS: {snapshot.updates.hostOsLabel}
                  {'\n'}Agent Runtime: {snapshot.updates.agentVersion}
                </bdi>
              </div>
            </ModalSheet>
          </div>
        ) : null}
      </div>
    </div>
  );
}
