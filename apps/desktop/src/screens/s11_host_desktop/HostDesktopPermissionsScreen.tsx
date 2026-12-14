import { useMemo, type ReactNode } from 'react';
import { createTranslator } from '@dictator-liberated/i18n';
import {
  SCREEN_STATE_INVENTORY,
  useBridge,
  type AnyScreenStateId,
  type HostDesktopStateId,
  type HostScriptPolicyItem,
  type PolicyRuleDecision,
  type ScreenId,
} from '../../bridge';
import {
  Badge,
  BellIcon,
  Button,
  CalendarIcon,
  Card,
  CodeIcon,
  DocumentIcon,
  HistoryIcon,
  HostDesktopIcon,
  LinkIcon,
  PluginPuzzleIcon,
  RefreshIcon,
  SectionHeader,
  SegmentedControl,
  SettingRow,
  ShieldCheckIcon,
  SlidersIcon,
  Switch,
  TelegramPaperPlaneIcon,
  TerminalIcon,
  TrashIcon,
  VolumeIcon,
  WarningTriangleIcon,
} from '../../components/ui';
import {
  formatRememberedConfirmation,
  type RememberedAnswerIconKind,
} from '../../utils/rememberedAnswerFormat';
import { useMotion } from '../../theme';
import '../s09_s15_styles.css';

export interface HostDesktopPermissionsScreenProps {
  readonly stateOverride?: HostDesktopStateId;
  readonly highlightedSetting?: string;
  readonly onNavigateScreen?: (screen: ScreenId, state?: AnyScreenStateId) => void;
}

const HOST_DESKTOP_STATES = SCREEN_STATE_INVENTORY['screen-host-desktop'];

const STATE_LABELS: Record<HostDesktopStateId, string> = {
  'os-granted': 'OS Granted',
  'os-missing': 'OS Missing',
  'remembered-answers': 'Remembered',
  'optional-adapters': 'Adapters',
};

export function HostDesktopPermissionsScreen({
  stateOverride,
  highlightedSetting,
}: HostDesktopPermissionsScreenProps) {
  const { snapshot, bridge, runAction, pushToast } = useBridge();
  const { reducedMotion } = useMotion();
  const tr = useMemo(() => createTranslator(snapshot.locale), [snapshot.locale]);
  const isRu = snapshot.locale === 'ru';

  const activeState: HostDesktopStateId =
    stateOverride ?? snapshot.activeStates['screen-host-desktop'];
  const hd = snapshot.hostDesktop;

  const isDebugStateBarVisible =
    import.meta.env.DEV &&
    typeof window !== 'undefined' &&
    new URLSearchParams(window.location.search).get('debug') === '1';

  const handleActionError = (err: unknown) => {
    pushToast({
      id: `host-desktop-err-${Date.now()}`,
      text: err instanceof Error ? err.message : String(err),
      tone: 'error',
    });
  };

  const switchState = (next: HostDesktopStateId) => {
    void runAction((b) => b.setScreenState('screen-host-desktop', next)).catch(handleActionError);
  };

  const ruleOptions: readonly { value: PolicyRuleDecision; label: string }[] = useMemo(
    () => [
      { value: 'allow', label: tr.t('common.allow') },
      { value: 'confirm', label: tr.t('common.confirmRule') },
      { value: 'deny', label: tr.t('common.deny') },
    ],
    [tr],
  );

  const scriptTitleMap: Record<HostScriptPolicyItem['id'], string> = {
    show_notification: tr.t('hostDesktop.scripts.showNotification'),
    set_volume: tr.t('hostDesktop.scripts.setVolume'),
    create_note: tr.t('hostDesktop.scripts.createNote'),
    todays_events: tr.t('hostDesktop.scripts.todaysEvents'),
    open_https_link: tr.t('hostDesktop.scripts.openLink'),
  };

  const scriptIconMap: Record<HostScriptPolicyItem['id'], ReactNode> = {
    show_notification: <BellIcon size={16} />,
    set_volume: <VolumeIcon size={16} />,
    create_note: <DocumentIcon size={16} />,
    todays_events: <CalendarIcon size={16} />,
    open_https_link: <LinkIcon size={16} />,
  };

  const renderRememberedIcon = (kind: RememberedAnswerIconKind): ReactNode => {
    switch (kind) {
      case 'telegram':
        return <TelegramPaperPlaneIcon size={15} />;
      case 'terminal':
        return <TerminalIcon size={15} />;
      case 'script':
        return <SlidersIcon size={15} />;
      case 'shield':
        return <ShieldCheckIcon size={15} />;
      case 'history':
      default:
        return <HistoryIcon size={15} />;
    }
  };

  const renderRememberedCard = () => (
    <Card>
      <SectionHeader
        icon={<HistoryIcon size={16} />}
        title={tr.t('hostDesktop.remembered.title')}
        actions={<Badge mono>{hd.rememberedAnswers.length}</Badge>}
      />
      {hd.rememberedAnswers.length === 0 ? (
        <div className="sen-empty-well">{tr.t('common.noResults')}</div>
      ) : (
        <div>
          {hd.rememberedAnswers.map((item) => {
            const fmt = formatRememberedConfirmation(item, {
              locale: snapshot.locale,
              alwaysAllowedRules: snapshot.telegramPolicy.alwaysAllowedRules,
            });
            return (
              <SettingRow
                key={item.id}
                icon={renderRememberedIcon(fmt.iconKind)}
                title={
                  <span
                    style={{
                      display: 'inline-flex',
                      alignItems: 'center',
                      gap: 8,
                      flexWrap: 'wrap',
                    }}
                  >
                    <span>{fmt.title}</span>
                    <Badge tone={fmt.badgeTone === 'healthy' ? 'healthy' : 'destructive'}>
                      {fmt.badgeLabel}
                    </Badge>
                  </span>
                }
                description={fmt.subtitle}
                actions={
                  <Button
                    size="sm"
                    icon={<TrashIcon size={14} />}
                    data-testid={`forget-remembered-${item.id}`}
                    onClick={() => {
                      void runAction((b) => b.forgetRememberedAnswer(item.id))
                        .then(() => {
                          pushToast({
                            id: `hd-forget-${Date.now()}`,
                            text: tr.t('toast.settingsSaved'),
                            tone: 'success',
                          });
                        })
                        .catch(handleActionError);
                    }}
                  >
                    {tr.t('common.forget')}
                  </Button>
                }
              />
            );
          })}
        </div>
      )}
    </Card>
  );

  const renderVaultSaveErrorCard = () => {
    if (hd.vaultSaveError == null) return null;
    return (
      <Card variant="alert" data-testid="host-desktop-vault-error-card">
        <SectionHeader
          title={tr.t('hostDesktop.saveError.title')}
          subtitle={hd.vaultSaveError}
          icon={<WarningTriangleIcon size={16} />}
          actions={
            <Button
              variant="primary"
              size="sm"
              icon={<RefreshIcon size={14} />}
              data-testid="retry-vault-save-btn"
              onClick={() => {
                void runAction((b) => b.setHostDesktopPrefs({}))
                  .then((updatedSnap) => {
                    if (updatedSnap.hostDesktop.vaultSaveError == null) {
                      pushToast({
                        id: `vault-retry-${Date.now()}`,
                        text: tr.t('toast.settingsSaved'),
                        tone: 'success',
                      });
                    }
                  })
                  .catch(handleActionError);
              }}
            >
              {tr.t('hostDesktop.saveError.retrySave')}
            </Button>
          }
        />
      </Card>
    );
  };

  const renderAdaptersCard = () => (
    <Card data-layer="OptionalAdaptersCard">
      <SectionHeader
        icon={<PluginPuzzleIcon size={16} />}
        title={tr.t('hostDesktop.adapters.title')}
        actions={<Badge>{isRu ? 'ЗАВИСИТ ОТ ПЛАТФОРМЫ' : 'PLATFORM-DEPENDENT'}</Badge>}
      />
      {hd.adapters.length === 0 ? (
        <div className="sen-empty-well" data-testid="host-desktop-no-adapters">
          {isRu
            ? 'На этой платформе пока нет дополнительных адаптеров рабочего стола.'
            : 'No optional host desktop adapters are available on this platform yet.'}
        </div>
      ) : (
        hd.adapters.map((adapter) => (
          <SettingRow
            key={adapter.id}
            icon={
              adapter.id === 'contacts-calendars' ? (
                <CalendarIcon size={15} />
              ) : adapter.id === 'os-notes-reminders' ? (
                <DocumentIcon size={15} />
              ) : (
                <CodeIcon size={15} />
              )
            }
            title={
              adapter.id === 'contacts-calendars'
                ? tr.t('hostDesktop.adapters.pim')
                : adapter.id === 'os-notes-reminders'
                  ? tr.t('hostDesktop.adapters.notesReminders')
                  : tr.t('hostDesktop.adapters.ideBridge')
            }
            description={
              adapter.id === 'contacts-calendars'
                ? tr.t('hostDesktop.adapters.pimDesc')
                : adapter.id === 'os-notes-reminders'
                  ? tr.t('hostDesktop.adapters.notesRemindersDesc')
                  : tr.t('hostDesktop.adapters.ideBridgeDesc')
            }
            actions={
              !adapter.availableOnPlatform ? (
                <Badge tone="warning">{tr.t('hostDesktop.adapters.notPresent')}</Badge>
              ) : (
                <Badge tone={adapter.connected ? 'healthy' : 'neutral'}>
                  {adapter.connected ? tr.t('model.statusConnected') : tr.t('common.disabled')}
                </Badge>
              )
            }
          />
        ))
      )}
    </Card>
  );

  return (
    <div
      className="sen-screen-root motion-panel"
      data-layer="Screen_HostDesktopPermissions"
      data-screen="screen-host-desktop"
      data-state={activeState}
      data-reduced-motion={reducedMotion ? 'true' : 'false'}
      dir={tr.direction}
    >
      {isDebugStateBarVisible ? (
        <div className="sen-screen-statebar">
          <span className="sen-screen-statebar-title">
            <HostDesktopIcon size={15} />
            <span>{tr.t('nav.screen.hostDesktop')}</span>
          </span>
          <div className="sen-state-pills" role="group" aria-label="Host desktop states">
            {HOST_DESKTOP_STATES.map((st) => (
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

      {/* State: os-granted */}
      {activeState === 'os-granted' ? (
        <div className="sen-stack" data-state="os-granted">
          {renderVaultSaveErrorCard()}
          <Card>
            <SectionHeader
              icon={<HostDesktopIcon size={16} />}
              title={tr.t('nav.screen.hostDesktop')}
            />
            <SettingRow
              id="accessibility-status"
              icon={<ShieldCheckIcon size={16} />}
              highlighted={highlightedSetting === 'accessibility'}
              title={tr.t('hostDesktop.accessibility.title')}
              description={
                hd.accessibilityGranted
                  ? tr.t('hostDesktop.accessibility.grantedDesc')
                  : tr.t('hostDesktop.accessibility.missingDesc')
              }
              actions={
                <Badge tone={hd.accessibilityGranted ? 'healthy' : 'warning'}>
                  {hd.accessibilityGranted ? tr.t('common.granted') : tr.t('common.missing')}
                </Badge>
              }
            />
          </Card>

          <Card data-layer="HostDesktopScriptsMatrix">
            <SectionHeader
              title={tr.t('hostDesktop.scripts.title')}
              icon={<ShieldCheckIcon size={16} />}
              actions={
                <Switch
                  label={tr.t('hostDesktop.scripts.title')}
                  checked={hd.scriptsMasterEnabled}
                  data-testid="switch-host-scripts-master"
                  onChange={(checked) => {
                    void runAction((b) =>
                      b.setHostDesktopPrefs({ scriptsMasterEnabled: checked }),
                    )
                      .then(() => {
                        pushToast({
                          id: `hd-scripts-master-${Date.now()}`,
                          text: tr.t('toast.settingsSaved'),
                          tone: 'success',
                        });
                      })
                      .catch(handleActionError);
                  }}
                />
              }
            />
            {hd.scripts.map((script) => (
              <SettingRow
                key={script.id}
                icon={scriptIconMap[script.id]}
                title={scriptTitleMap[script.id]}
                description={
                  script.id === 'create_note'
                    ? typeof navigator !== 'undefined' && /windows/i.test(navigator.userAgent)
                      ? '%LOCALAPPDATA%\\Dictator\\Notes'
                      : '~/.local/share/dictator-liberated/notes'
                    : undefined
                }
                actions={
                  <span
                    style={{
                      display: 'inline-flex',
                      alignItems: 'center',
                      gap: 8,
                      flexWrap: 'wrap',
                      justifyContent: 'flex-end',
                    }}
                  >
                    {script.id === 'create_note' ? (
                      <Button
                        size="sm"
                        variant="ghost"
                        data-testid="open-notes-folder-btn"
                        onClick={() => {
                          void bridge.revealInFileManager('__notes__').catch(handleActionError);
                        }}
                      >
                        {snapshot.locale === 'ru' ? 'Открыть папку' : 'Open folder'}
                      </Button>
                    ) : null}
                    <SegmentedControl
                      ariaLabel={scriptTitleMap[script.id]}
                      value={script.decision}
                      options={ruleOptions}
                      data-testid={`script-rule-${script.id}`}
                      onChange={(decision) => {
                        void runAction((b) => b.updateHostScriptRule(script.id, decision))
                          .then(() => {
                            pushToast({
                              id: `hd-rule-${Date.now()}`,
                              text: tr.t('toast.settingsSaved'),
                              tone: 'success',
                            });
                          })
                          .catch(handleActionError);
                      }}
                    />
                  </span>
                }
              />
            ))}
          </Card>

          {renderRememberedCard()}
          {renderAdaptersCard()}
        </div>
      ) : null}

      {/* State: os-missing */}
      {activeState === 'os-missing' ? (
        <div className="sen-stack" data-state="os-missing">
          <Card variant="alert">
            <SectionHeader
              title={tr.t('hostDesktop.accessibility.missingTitle')}
              subtitle={tr.t('hostDesktop.accessibility.missingDesc')}
              icon={<WarningTriangleIcon size={16} />}
              actions={
                <Button
                  variant="primary"
                  size="sm"
                  icon={<ShieldCheckIcon size={14} />}
                  data-testid="turn-on-os-accessibility-btn"
                  onClick={() => {
                    void runAction((b) => b.grantPermission('accessibility'))
                      .then(() => {
                        pushToast({
                          id: `hd-grant-${Date.now()}`,
                          text: tr.t('toast.settingApplied'),
                          tone: 'success',
                        });
                      })
                      .catch(handleActionError);
                  }}
                >
                  {tr.t('hostDesktop.accessibility.turnOnOs')}
                </Button>
              }
            />
          </Card>
        </div>
      ) : null}

      {/* State: remembered-answers */}
      {activeState === 'remembered-answers' ? (
        <div className="sen-stack" data-state="remembered-answers">
          {renderVaultSaveErrorCard()}

          {renderRememberedCard()}
        </div>
      ) : null}

      {/* State: optional-adapters */}
      {activeState === 'optional-adapters' ? (
        <div className="sen-stack" data-state="optional-adapters">
          {renderAdaptersCard()}
        </div>
      ) : null}
    </div>
  );
}
