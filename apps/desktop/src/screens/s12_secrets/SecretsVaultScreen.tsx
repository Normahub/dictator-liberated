import { useEffect, useMemo, useState } from 'react';
import { createTranslator } from '@dictator-liberated/i18n';
import { isWindowBackgrounded } from '../../utils/windowVisibility';
import {
  SCREEN_STATE_INVENTORY,
  useBridge,
  type AnyScreenStateId,
  type ScreenId,
  type SecretsStateId,
} from '../../bridge';
import {
  Badge,
  Button,
  Card,
  KeyVaultIcon,
  Meter,
  PlusIcon,
  SectionHeader,
  SecretInput,
  SettingRow,
  ShieldCheckIcon,
  ShieldAlertIcon,
  StopSquareIcon,
  Switch,
  TextInput,
  TrashIcon,
  WarningTriangleIcon,
} from '../../components/ui';
import { useMotion } from '../../theme';
import '../s09_s15_styles.css';

export interface SecretsVaultScreenProps {
  readonly stateOverride?: SecretsStateId;
  readonly highlightedSetting?: string;
  readonly onNavigateScreen?: (screen: ScreenId, state?: AnyScreenStateId) => void;
}

const SECRETS_STATES = SCREEN_STATE_INVENTORY['screen-secrets'];

const STATE_LABELS: Record<SecretsStateId, string> = {
  empty: 'Empty',
  'agent-requested': 'Agent Requested',
  'stored-masked': 'Stored Masked',
};

export function SecretsVaultScreen({
  stateOverride,
  highlightedSetting,
}: SecretsVaultScreenProps) {
  const { snapshot, runAction, pushToast } = useBridge();
  const { reducedMotion } = useMotion();
  const tr = useMemo(() => createTranslator(snapshot.locale), [snapshot.locale]);
  const isRu = snapshot.locale === 'ru';

  const activeState: SecretsStateId = stateOverride ?? snapshot.activeStates['screen-secrets'];
  const sec = snapshot.secrets;

  const isDebugStateBarVisible =
    import.meta.env.DEV &&
    typeof window !== 'undefined' &&
    new URLSearchParams(window.location.search).get('debug') === '1';

  const [newName, setNewName] = useState('');
  const [newValue, setNewValue] = useState('');
  const [exportToVm, setExportToVm] = useState(true);
  const [requestInputs, setRequestInputs] = useState<Record<string, string>>({});
  const [elapsedExtraSec, setElapsedExtraSec] = useState(0);

  const pendingList = sec.pendingRequests;
  const pendingKey = sec.pendingRequests
    .map((r) => `${r.id}:${r.requestedSecondsAgo}`)
    .join('|');

  useEffect(() => {
    setElapsedExtraSec(0);
  }, [pendingKey]);

  useEffect(() => {
    if (activeState !== 'agent-requested' && sec.pendingRequests.length === 0) {
      return undefined;
    }
    const timer = window.setInterval(() => {
      if (!isWindowBackgrounded()) {
        setElapsedExtraSec((s) => s + 1);
      }
    }, 1000);
    return () => {
      window.clearInterval(timer);
    };
  }, [activeState, sec.pendingRequests.length]);

  const handleActionError = (err: unknown) => {
    pushToast({
      id: `secrets-err-${Date.now()}`,
      text: err instanceof Error ? err.message : String(err),
      tone: 'error',
    });
  };

  const switchState = (next: SecretsStateId) => {
    void runAction((b) => b.setScreenState('screen-secrets', next)).catch(handleActionError);
  };

  const handleSaveNewSecret = () => {
    const cleanName = newName.trim().toUpperCase();
    if (!cleanName || !newValue) return;
    void runAction((b) => b.saveSecret(cleanName, newValue, exportToVm))
      .then((snap) => {
        if (snap.secrets.storedSecrets.some((s) => s.name === cleanName)) {
          setNewName('');
          setNewValue('');
          setExportToVm(true);
          pushToast({
            id: `sec-save-${Date.now()}`,
            text: tr.t('toast.secretSaved'),
            tone: 'success',
          });
        }
      })
      .catch(handleActionError);
  };

  const renderAddSecretForm = () => (
    <div className="sen-inline-form" data-layer="AddSecretForm">
      <div style={{ flex: '0 1 220px', minWidth: 160 }}>
        <TextInput
          ariaLabel="Secret name"
          placeholder={tr.t('secrets.input.namePlaceholder')}
          value={newName}
          mono
          data-testid="secret-name-input"
          onChange={(val) => {
            setNewName(val.toUpperCase());
          }}
        />
      </div>
      <div style={{ flex: '1 1 220px', minWidth: 160 }}>
        <SecretInput
          ariaLabel="Secret value"
          placeholder={tr.t('secrets.input.valuePlaceholder')}
          value={newValue}
          data-testid="secret-value-input"
          onChange={setNewValue}
        />
      </div>
      <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
        <Switch
          checked={exportToVm}
          label={tr.t('secrets.input.exportToVm')}
          data-testid="secret-export-to-vm-switch"
          onChange={setExportToVm}
        />
        <span style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
          {tr.t('secrets.input.exportToVm')}
        </span>
      </div>
      <Button
        variant="primary"
        size="sm"
        icon={<PlusIcon size={14} />}
        disabled={!newName.trim() || !newValue}
        data-testid="secret-save-btn"
        onClick={handleSaveNewSecret}
      >
        {tr.t('common.save')}
      </Button>
    </div>
  );

  return (
    <div
      className="sen-screen-root motion-panel"
      data-layer="Screen_SecretsVault"
      data-screen="screen-secrets"
      data-state={activeState}
      data-reduced-motion={reducedMotion ? 'true' : 'false'}
      dir={tr.direction}
    >
      {isDebugStateBarVisible ? (
        <div className="sen-screen-statebar">
          <span className="sen-screen-statebar-title">
            <KeyVaultIcon size={15} />
            <span>{tr.t('nav.screen.secrets')}</span>
          </span>
          <div className="sen-state-pills" role="group" aria-label="Secrets vault states">
            {SECRETS_STATES.map((st) => (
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

      {/* State: empty */}
      {activeState === 'empty' ? (
        <div className="sen-stack" data-state="empty">
          <Card variant="dashed">
            <SectionHeader
              icon={<ShieldAlertIcon size={16} />}
              title={tr.t('secrets.privacy.title')}
              subtitle={tr.t('secrets.privacy.desc')}
            />
          </Card>

          <Card>
            <SectionHeader
              icon={<KeyVaultIcon size={16} />}
              title={tr.t('secrets.stored.title')}
              actions={<Badge mono>0</Badge>}
            />
            <div className="sen-empty-well" data-testid="secrets-empty-box">
              {tr.t('secrets.stored.empty')}
            </div>
            {renderAddSecretForm()}
          </Card>
        </div>
      ) : null}

      {/* State: agent-requested */}
      {activeState === 'agent-requested' ? (
        <div className="sen-stack" data-state="agent-requested">
          {pendingList.map((req) => {
            const elapsed = req.requestedSecondsAgo + elapsedExtraSec;
            const remaining = Math.max(0, req.timeoutSeconds - elapsed);
            const val = requestInputs[req.id] ?? '';
            return (
              <Card key={req.id} variant="alert" data-layer="AgentSecretRequestCard">
                <SectionHeader
                  title={tr.t('secrets.requested.title')}
                  subtitle={
                    isRu
                      ? `Причина: «${req.reason}» · Запрошено ${elapsed} с назад`
                      : `Stated reason: "${req.reason}" · Requested ${elapsed}s ago`
                  }
                  icon={<WarningTriangleIcon size={16} />}
                  actions={
                    <Badge tone="warning" mono data-testid="secret-request-countdown">
                      <bdi dir="ltr">
                        {isRu ? 'ОЖИДАНИЕ' : 'WAITING'} · {remaining}s / {req.timeoutSeconds}s
                      </bdi>
                    </Badge>
                  }
                />
                <Meter
                  value={remaining}
                  max={req.timeoutSeconds}
                  label={req.secretName}
                  detail={isRu ? `Осталось ${remaining} с` : `${remaining}s remaining`}
                  tone={remaining < 30 ? 'destructive' : 'warning'}
                />
                <div className="sen-inline-form" style={{ borderTop: 0, paddingTop: 0 }}>
                  <div style={{ flex: '1 1 240px', minWidth: 180 }}>
                    <SecretInput
                      ariaLabel={isRu ? `Значение для ${req.secretName}` : `Value for ${req.secretName}`}
                      placeholder={tr.t('secrets.requested.valuePlaceholder')}
                      value={val}
                      data-testid="secret-request-input"
                      onChange={(next) => {
                        setRequestInputs((prev) => ({ ...prev, [req.id]: next }));
                      }}
                    />
                  </div>
                  <Button
                    variant="primary"
                    size="sm"
                    icon={<ShieldCheckIcon size={14} />}
                    disabled={!val.trim()}
                    data-testid="secret-request-save-btn"
                    onClick={() => {
                      if (sec.pendingRequests.some((r) => r.id === req.id)) {
                        void runAction((b) => b.respondSecretRequest(req.id, val))
                          .then(() => {
                            pushToast({
                              id: `sec-req-save-${Date.now()}`,
                              text: tr.t('toast.secretSaved'),
                              tone: 'success',
                            });
                          })
                          .catch(handleActionError);
                      } else {
                        void runAction((b) => b.saveSecret(req.secretName, val, true))
                          .then(() => {
                            pushToast({
                              id: `sec-req-save2-${Date.now()}`,
                              text: tr.t('toast.secretSaved'),
                              tone: 'success',
                            });
                          })
                          .catch(handleActionError);
                      }
                    }}
                  >
                    {tr.t('secrets.requested.saveUnblock')}
                  </Button>
                  <Button
                    size="sm"
                    icon={<StopSquareIcon size={14} />}
                    data-testid="secret-request-decline-btn"
                    onClick={() => {
                      if (sec.pendingRequests.some((r) => r.id === req.id)) {
                        void runAction((b) => b.respondSecretRequest(req.id, null))
                          .then(() => {
                            pushToast({
                              id: `sec-dec-${Date.now()}`,
                              text: isRu
                                ? `Запрос секрета ${req.secretName} отклонён`
                                : `Declined secret request ${req.secretName}`,
                              tone: 'info',
                            });
                          })
                          .catch(handleActionError);
                      } else {
                        pushToast({
                          id: `sec-dec-${Date.now()}`,
                          text: isRu
                            ? `Запрос секрета ${req.secretName} отклонён`
                            : `Declined secret request ${req.secretName}`,
                          tone: 'warning',
                        });
                        switchState('stored-masked');
                      }
                    }}
                  >
                    {tr.t('common.decline')}
                  </Button>
                </div>
              </Card>
            );
          })}
        </div>
      ) : null}

      {/* State: stored-masked */}
      {activeState === 'stored-masked' ? (
        <div className="sen-stack" data-state="stored-masked">
          <Card data-layer="StoredSecretsCard">
            <SectionHeader
              icon={<KeyVaultIcon size={16} />}
              title={tr.t('secrets.stored.title')}
              actions={<Badge mono>{sec.storedSecrets.length}</Badge>}
            />
            {sec.storedSecrets.length === 0 ? (
              <div className="sen-empty-well">{tr.t('secrets.stored.empty')}</div>
            ) : (
              <div>
                {sec.storedSecrets.map((slot) => (
                  <SettingRow
                    key={slot.name}
                    icon={<KeyVaultIcon size={15} />}
                    highlighted={highlightedSetting === slot.name}
                    title={slot.name}
                    description={
                      slot.exportToVm
                        ? isRu
                          ? `${slot.maskedPreview} · Доступно в виртуальной среде`
                          : `${slot.maskedPreview} · Available to virtual workspace`
                        : isRu
                          ? `${slot.maskedPreview} · Хранится только на этом компьютере`
                          : `${slot.maskedPreview} · Kept strictly on this computer`
                    }
                    actions={
                      <div style={{ display: 'inline-flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                        <Badge tone={slot.exportToVm ? 'primary' : 'neutral'}>
                          {slot.exportToVm
                            ? tr.t('secrets.badge.vmExport')
                            : tr.t('secrets.badge.hostOnly')}
                        </Badge>
                        <Button
                          size="sm"
                          icon={<TrashIcon size={14} />}
                          data-testid={`delete-secret-${slot.name}`}
                          onClick={() => {
                            void runAction((b) => b.deleteSecret(slot.name))
                              .then(() => {
                                pushToast({
                                  id: `sec-del-${Date.now()}`,
                                  text: tr.t('toast.secretDeleted'),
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
              </div>
            )}
            {renderAddSecretForm()}
          </Card>
        </div>
      ) : null}
    </div>
  );
}
