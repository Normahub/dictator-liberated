import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { createTranslator, getDirection } from '@dictator-liberated/i18n';
import {
  SCREEN_STATE_INVENTORY,
  useBridge,
  type AgentProfileFiles,
  type AgentProfileTarget,
  type ModelStateId,
  type ProtocolFamily,
  type ProviderAccount,
  type ProviderKind,
  type ReasoningEffort,
} from '../../bridge';
import {
  ActivityIcon,
  Badge,
  Button,
  Card,
  CheckIcon,
  ComputerVmIcon,
  DocumentIcon,
  EditIcon,
  ExternalLinkIcon,
  FolderIcon,
  GlobeIcon,
  KeyVaultIcon,
  ModalSheet,
  PlusIcon,
  ProviderIcon,
  RefreshIcon,
  SearchablePicker,
  SecretInput,
  SectionHeader,
  SegmentedControl,
  SelectMenu,
  SettingRow,
  SlidersIcon,
  SparkleCpuIcon,
  Stepper,
  Switch,
  TextInput,
  TrashIcon,
  WarningTriangleIcon,
} from '../../components/ui';
import '../s01_s08_styles.css';

type BrandProvider =
  | 'normahub'
  | 'openai'
  | 'anthropic'
  | 'openrouter'
  | 'xai'
  | 'ollama'
  | 'lmstudio'
  | 'custom';

function resolveBrandProvider(kind: string): BrandProvider {
  switch (kind) {
    case 'normahub':
    case 'normahub.cc':
      return 'normahub';
    case 'openai':
      return 'openai';
    case 'anthropic':
      return 'anthropic';
    case 'openrouter':
      return 'openrouter';
    case 'xai':
      return 'xai';
    case 'local-ollama':
    case 'ollama':
    case 'ollama-cloud':
      return 'ollama';
    case 'local-lmstudio':
    case 'lmstudio':
    case 'lm-studio':
      return 'lmstudio';
    case 'custom-endpoint':
    case 'local-omniroute':
    default:
      return 'custom';
  }
}

function getProviderKeyUrl(kind: ProviderKind): string {
  switch (kind) {
    case 'normahub':
      return 'https://normahub.cc/dashboard/';
    case 'openai':
      return 'https://platform.openai.com/api-keys';
    case 'anthropic':
      return 'https://console.anthropic.com/settings/keys';
    case 'xai':
      return 'https://console.x.ai';
    case 'ollama-cloud':
      return 'https://ollama.com/settings/keys';
    case 'openrouter':
    default:
      return 'https://openrouter.ai/keys';
  }
}

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B';
  if (bytes < 1024) return `${Math.round(bytes)} B`;
  const kb = bytes / 1024;
  return kb >= 100 ? `${Math.round(kb)} KB` : `${kb.toFixed(1)} KB`;
}

function tFallback(
  tr: { readonly t: (key: never) => string },
  key: string,
  fallback: string,
): string {
  const res = tr.t(key as never);
  return res === key ? fallback : res;
}

function resolveModelStateLabel(state: ModelStateId): string {
  switch (state) {
    case 'unconfigured':
      return 'Unconfigured';
    case 'key-unsaved':
      return 'Key Unsaved';
    case 'oauth-pending':
      return 'OAuth Pending';
    case 'configured':
      return 'Configured';
    case 'local-health':
      return 'Local Health';
    case 'quota-eval':
      return 'Quota & Eval';
    case 'vm-internet-off':
      return 'VM Net Off';
    case 'local-custom-forms':
      return 'Local/Custom';
  }
}

function isDebugEnabled(propOverride?: boolean): boolean {
  if (propOverride !== undefined) return propOverride;
  if (!import.meta.env.DEV || typeof window === 'undefined') return false;
  return new URLSearchParams(window.location.search).get('debug') === '1';
}

export interface ModelProviderScreenProps {
  readonly debugStates?: boolean;
}

export function ModelProviderScreen({ debugStates }: ModelProviderScreenProps = {}) {
  const { bridge, snapshot, runAction, pushToast } = useBridge();
  const tr = useMemo(() => createTranslator(snapshot.locale), [snapshot.locale]);
  const dir = getDirection(snapshot.locale);
  const isRu = snapshot.locale === 'ru';
  const showDebugBar = isDebugEnabled(debugStates);

  const reasoningEfforts = useMemo<readonly { value: ReasoningEffort; label: string }[]>(
    () => [
      { value: 'none', label: tr.t('model.effort.none') },
      { value: 'minimal', label: tr.t('chat.effort.minimal') },
      { value: 'low', label: tr.t('model.effort.low') },
      { value: 'medium', label: tr.t('model.effort.medium') },
      { value: 'high', label: tr.t('model.effort.high') },
      { value: 'extra-high', label: tr.t('chat.effort.extraHigh') },
      { value: 'max', label: tr.t('model.effort.max') },
    ],
    [tr],
  );

  const notifySuccess = useCallback(
    (
      key:
        | 'toast.providerConnected'
        | 'toast.providerActivated'
        | 'toast.providerRemoved'
        | 'toast.modelsRefreshed'
        | 'toast.modelUpdated'
        | 'toast.settingsSaved',
    ) => {
      pushToast({
        id: `model-${key}-${Date.now()}`,
        text: tr.t(key),
        tone: 'success',
      });
    },
    [pushToast, tr],
  );

  const activeState = snapshot.activeStates['screen-model'];
  const modelsState = snapshot.models;

  const [selectedKeyProvider, setSelectedKeyProvider] = useState<ProviderKind>('normahub');
  const [apiKeyDraft, setApiKeyDraft] = useState<string>(snapshot.unsavedApiKeyDraft || '');
  const [showDisconnected, setShowDisconnected] = useState<boolean>(false);
  const [modelPickerOpen, setModelPickerOpen] = useState<boolean>(false);
  const [fetchingModels, setFetchingModels] = useState<boolean>(false);
  const [customPrimaryInput, setCustomPrimaryInput] = useState<string>(
    modelsState.primaryModelId || '',
  );
  const currentAutoCompact = modelsState.autoCompactTokens ?? 250_000;
  const [autoCompactInput, setAutoCompactInput] = useState<string>(String(currentAutoCompact));

  useEffect(() => {
    setAutoCompactInput(String(modelsState.autoCompactTokens ?? 250_000));
  }, [modelsState.autoCompactTokens]);

  // Local & Custom Endpoint Inline Form States
  const [localKind, setLocalKind] = useState<'local-ollama' | 'local-lmstudio' | 'local-omniroute'>('local-ollama');
  const [localUrl, setLocalUrl] = useState('http://127.0.0.1:11434/v1');
  const [customName, setCustomName] = useState('');
  const [customUrl, setCustomUrl] = useState('');
  const [customProtocol, setCustomProtocol] = useState<ProtocolFamily>('auto');
  const [customModelId, setCustomModelId] = useState('');
  const [customApiKey, setCustomApiKey] = useState('');

  // Custom Provider Edit Modal State (never pre-populates vaulted secret key)
  const [editingCustomId, setEditingCustomId] = useState<string | null>(null);
  const [editCustomName, setEditCustomName] = useState('');
  const [editCustomUrl, setEditCustomUrl] = useState('');
  const [editCustomProtocol, setEditCustomProtocol] = useState<ProtocolFamily>('auto');
  const [editCustomModelId, setEditCustomModelId] = useState('');
  const [editCustomApiKey, setEditCustomApiKey] = useState('');
  const [savingCustomEdit, setSavingCustomEdit] = useState(false);

  const [profileFiles, setProfileFiles] = useState<AgentProfileFiles | null>(null);
  const [openingProfileTarget, setOpeningProfileTarget] = useState<AgentProfileTarget | null>(null);

  const handleError = useCallback(
    (err: unknown) => {
      pushToast({
        id: `model-err-${Date.now()}`,
        text: err instanceof Error ? err.message : String(err),
        tone: 'error',
      });
    },
    [pushToast],
  );

  // Track latest bridge ref so unmount cleanup never fires stale closures
  const bridgeRef = useRef(bridge);
  bridgeRef.current = bridge;

  useEffect(() => {
    const activeId = modelsState.activeProviderId;
    const activeAcc = activeId
      ? modelsState.accounts.find((a) => a.id === activeId)
      : undefined;
    const canAutoFetch = Boolean(
      activeAcc && (activeAcc.connected || activeAcc.authMethod === 'local-loopback'),
    );
    if (
      activeId &&
      canAutoFetch &&
      modelsState.availableModels.length === 0 &&
      !modelsState.modelsFetchError
    ) {
      void runAction((b) => b.fetchProviderModels(activeId)).catch(() => undefined);
    }
    // Only auto-fetch on initial screen mount or provider change
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [modelsState.activeProviderId]);

  useEffect(() => {
    let cancelled = false;
    if (!bridge.getAgentProfileFiles) {
      return undefined;
    }
    void bridge
      .getAgentProfileFiles()
      .then((res) => {
        if (!cancelled) {
          setProfileFiles(res);
        }
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [bridge]);

  // CRITICAL SECURITY INVARIANT:
  // Leaving the Model page or unmounting MUST clear any unsaved API key draft immediately.
  useEffect(() => {
    return () => {
      setApiKeyDraft('');
      setCustomApiKey('');
      setEditCustomApiKey('');
      void bridgeRef.current.clearUnsavedApiKeyDraft();
    };
  }, []);

  const openCustomProviderEditor = (acc: ProviderAccount) => {
    setEditingCustomId(acc.id);
    setEditCustomName(acc.displayName || '');
    setEditCustomUrl(acc.baseUrl || '');
    setEditCustomProtocol(acc.protocol ?? 'auto');
    const matchingModel = modelsState.availableModels.find((m) => m.providerId === acc.id)?.id;
    setEditCustomModelId(acc.suggestedModels?.[0] ?? matchingModel ?? '');
    setEditCustomApiKey('');
  };

  const closeCustomProviderEditor = () => {
    setEditingCustomId(null);
    setEditCustomApiKey('');
  };

  // Sort accounts deterministically: active -> connected -> NormaHub first -> alphabetical
  const sortedAccounts = useMemo(() => {
    return [...modelsState.accounts].sort((a, b) => {
      if (a.active !== b.active) return a.active ? -1 : 1;
      if (a.connected !== b.connected) return a.connected ? -1 : 1;
      const aNorma = a.kind === 'normahub' || a.id === 'normahub';
      const bNorma = b.kind === 'normahub' || b.id === 'normahub';
      if (aNorma !== bNorma) return aNorma ? -1 : 1;
      return a.displayName.localeCompare(b.displayName);
    });
  }, [modelsState.accounts]);

  const visibleAccounts = useMemo(() => {
    if (showDisconnected || activeState === 'unconfigured') {
      return sortedAccounts;
    }
    const connected = sortedAccounts.filter((a) => a.connected || a.active);
    return connected.length > 0 ? connected : sortedAccounts;
  }, [sortedAccounts, showDisconnected, activeState]);

  const modelSelectOptions = useMemo(
    () =>
      modelsState.availableModels.map((m) => ({
        value: m.id,
        label: m.displayName,
        detail: `${m.providerLabel} · ${m.contextWindow.toLocaleString()} ctx`,
      })),
    [modelsState.availableModels],
  );

  const quotaPreset =
    modelsState.dailyQuotaLimit === 0
      ? '0'
      : modelsState.dailyQuotaLimit === 500
        ? '500'
        : modelsState.dailyQuotaLimit === 1000
          ? '1000'
          : 'custom';

  const normahubDesc = tFallback(
    tr,
    'model.provider.normahubDesc',
    'normahub.cc — Sign in with OAuth or API key (OpenAI-compatible models)',
  );
  const normahubBadge = tFallback(tr, 'model.provider.normahubBadge', 'Discounts');
  const apiKeyVaultDesc = tFallback(
    tr,
    'model.apiKeyVaultDesc',
    'Saved securely on this device',
  );
  const localServerDesc = tFallback(
    tr,
    'model.localServerDesc',
    'Local AI server on this computer',
  );
  const customDesc = tFallback(
    tr,
    'model.provider.customDesc',
    'Any OpenAI-compatible API endpoint',
  );

  const describeAuthMethod = (authMethod: ProviderAccount['authMethod']): string => {
    switch (authMethod) {
      case 'oauth-pkce':
        return normahubDesc;
      case 'api-key':
        return apiKeyVaultDesc;
      case 'local-loopback':
        return localServerDesc;
      case 'custom-endpoint':
        return customDesc;
    }
  };

  const handleOpenProfileTarget = useCallback(
    (target: AgentProfileTarget) => {
      if (!bridge.openAgentProfileFile) return;
      setOpeningProfileTarget(target);
      void bridge
        .openAgentProfileFile(target)
        .then((updated) => {
          setProfileFiles(updated);
        })
        .catch(handleError)
        .finally(() => {
          setOpeningProfileTarget((curr) => (curr === target ? null : curr));
        });
    },
    [bridge, handleError],
  );

  const renderAgentProfileCard = () => {
    const profileSpecs: readonly {
      readonly id: 'soul' | 'user' | 'memory';
      readonly fileName: string;
      readonly titleKey:
        | 'model.agentProfile.soulTitle'
        | 'model.agentProfile.userTitle'
        | 'model.agentProfile.memoryTitle';
      readonly descKey:
        | 'model.agentProfile.soulDesc'
        | 'model.agentProfile.userDesc'
        | 'model.agentProfile.memoryDesc';
    }[] = [
      {
        id: 'soul',
        fileName: 'SOUL.md',
        titleKey: 'model.agentProfile.soulTitle',
        descKey: 'model.agentProfile.soulDesc',
      },
      {
        id: 'user',
        fileName: 'USER.md',
        titleKey: 'model.agentProfile.userTitle',
        descKey: 'model.agentProfile.userDesc',
      },
      {
        id: 'memory',
        fileName: 'MEMORY.md',
        titleKey: 'model.agentProfile.memoryTitle',
        descKey: 'model.agentProfile.memoryDesc',
      },
    ];

    return (
      <Card data-layer="AgentProfileCard" data-testid="model-agent-profile-card">
        <SectionHeader
          icon={<DocumentIcon size={16} />}
          title={tr.t('model.agentProfile.title')}
          subtitle={tr.t('model.agentProfile.subtitle')}
          actions={
            <Button
              size="sm"
              icon={<FolderIcon size={14} />}
              data-testid="agent-profile-open-folder-btn"
              disabled={openingProfileTarget === 'folder'}
              onClick={() => {
                handleOpenProfileTarget('folder');
              }}
            >
              {tr.t('model.agentProfile.openFolder')}
            </Button>
          }
        />
        {profileSpecs.map((spec) => {
          const info = profileFiles?.files.find((f) => f.id === spec.id);
          return (
            <SettingRow
              key={spec.id}
              icon={<DocumentIcon size={15} />}
              title={
                <span style={{ display: 'inline-flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
                  <bdi dir="ltr" style={{ fontFamily: 'var(--font-mono)' }}>
                    {info?.fileName ?? spec.fileName}
                  </bdi>
                  <span style={{ color: 'var(--text-muted)' }}>·</span>
                  <span>{tr.t(spec.titleKey)}</span>
                </span>
              }
              description={tr.t(spec.descKey)}
              actions={
                <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
                  {info ? (
                    <Badge mono>
                      <bdi dir="ltr">{formatBytes(info.sizeBytes)}</bdi>
                    </Badge>
                  ) : null}
                  <Button
                    size="sm"
                    icon={<ExternalLinkIcon size={14} />}
                    data-testid={`agent-profile-open-${spec.id}-btn`}
                    disabled={openingProfileTarget === spec.id}
                    onClick={() => {
                      handleOpenProfileTarget(spec.id);
                    }}
                  >
                    {tr.t('model.agentProfile.openFile')}
                  </Button>
                </div>
              }
            />
          );
        })}
        <div
          data-testid="agent-profile-dir-footer"
          style={{
            display: 'flex',
            alignItems: 'center',
            gap: 6,
            flexWrap: 'wrap',
            paddingTop: 8,
            borderTop: '1px solid var(--border-hairline, #e5e5e5)',
            fontSize: 11.5,
            color: 'var(--text-secondary)',
          }}
        >
          <FolderIcon size={13} />
          <bdi
            dir="ltr"
            className="sen-selectable-text"
            style={{ fontFamily: 'var(--font-mono)', wordBreak: 'break-all' }}
          >
            {profileFiles?.profileDir ?? '~/.dictator-liberated/agent'}
          </bdi>
        </div>
      </Card>
    );
  };

  const renderNormahubDiscountBadge = () => (
    <span className="sen-normahub-discount-badge" data-testid="normahub-discounts-badge">
      <svg
        width="12"
        height="12"
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        strokeWidth="2"
        strokeLinecap="round"
        strokeLinejoin="round"
        aria-hidden="true"
        style={{ flexShrink: 0 }}
      >
        <line x1="19" y1="5" x2="5" y2="19" />
        <circle cx="6.5" cy="6.5" r="2.5" />
        <circle cx="17.5" cy="17.5" r="2.5" />
      </svg>
      <span>{normahubBadge}</span>
    </span>
  );

  return (
    <div
      className="sen-screen-root"
      data-layer="Screen_ModelProviderSettings"
      data-state={activeState}
      data-testid="screen-model"
      dir={dir}
      lang={snapshot.locale}
    >
      {showDebugBar ? (
        <div className="sen-screen-statebar">
          <span className="sen-screen-statebar-title">
            <SparkleCpuIcon size={15} />
            <span>{tr.t('nav.screen.model')}</span>
            <Badge mono>{activeState}</Badge>
          </span>
          <SegmentedControl
            ariaLabel="Model provider state selector"
            value={activeState}
            data-testid="model-state-switcher"
            onChange={(next) => {
              void runAction((b) => b.setScreenState('screen-model', next)).catch(handleError);
            }}
            options={SCREEN_STATE_INVENTORY['screen-model'].map((s) => ({
              value: s,
              label: resolveModelStateLabel(s),
            }))}
          />
        </div>
      ) : null}

      {/* Unconfigured Alert */}
      {activeState === 'unconfigured' && (
        <div className="sen-screen-stack">
          <Card variant="alert" data-testid="model-unconfigured-alert">
            <SectionHeader
              icon={<WarningTriangleIcon size={16} />}
              title={tr.t('model.unconfigured.title')}
              subtitle={tr.t('model.unconfigured.desc')}
            />
          </Card>

          <Card data-layer="AccountsCard_Unconfigured">
            <SectionHeader
              icon={<KeyVaultIcon size={16} />}
              title={tr.t('model.accounts.title')}
            />
            <SettingRow
              highlighted
              icon={<ProviderIcon provider="normahub" size={18} />}
              title={
                <span style={{ display: 'inline-flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
                  <span>{tr.t('model.provider.normahub')}</span>
                  {renderNormahubDiscountBadge()}
                </span>
              }
              description={normahubDesc}
              actions={
                <div style={{ display: 'inline-flex', gap: 6, flexWrap: 'wrap' }}>
                  <Button
                    size="sm"
                    variant="primary"
                    icon={<GlobeIcon size={14} />}
                    data-testid="model-normahub-oauth-btn"
                    onClick={() => {
                      void runAction((b) => b.startNormahubOAuth()).catch(handleError);
                    }}
                  >
                    {tr.t('model.action.signInBrowser')}
                  </Button>
                  <Button
                    size="sm"
                    icon={<KeyVaultIcon size={14} />}
                    data-testid="model-normahub-key-btn"
                    onClick={() => {
                      setSelectedKeyProvider('normahub');
                      void runAction((b) => b.setScreenState('screen-model', 'key-unsaved')).catch(
                        handleError,
                      );
                    }}
                  >
                    {tr.t('model.action.configureKey')}
                  </Button>
                </div>
              }
            />
            <SettingRow
              icon={<ProviderIcon provider="openrouter" size={18} />}
              title="OpenRouter"
              description={apiKeyVaultDesc}
              actions={
                <Button
                  size="sm"
                  icon={<KeyVaultIcon size={14} />}
                  onClick={() => {
                    setSelectedKeyProvider('openrouter');
                    void runAction((b) => b.setScreenState('screen-model', 'key-unsaved')).catch(
                      handleError,
                    );
                  }}
                >
                  {tr.t('model.action.configureKey')}
                </Button>
              }
            />
            <SettingRow
              icon={<ProviderIcon provider="anthropic" size={18} />}
              title="Anthropic"
              description={apiKeyVaultDesc}
              actions={
                <Button
                  size="sm"
                  icon={<KeyVaultIcon size={14} />}
                  onClick={() => {
                    setSelectedKeyProvider('anthropic');
                    void runAction((b) => b.setScreenState('screen-model', 'key-unsaved')).catch(
                      handleError,
                    );
                  }}
                >
                  {tr.t('model.action.configureKey')}
                </Button>
              }
            />
            <SettingRow
              icon={<ProviderIcon provider="openai" size={18} />}
              title="OpenAI"
              description={apiKeyVaultDesc}
              actions={
                <Button
                  size="sm"
                  icon={<KeyVaultIcon size={14} />}
                  onClick={() => {
                    setSelectedKeyProvider('openai');
                    void runAction((b) => b.setScreenState('screen-model', 'key-unsaved')).catch(
                      handleError,
                    );
                  }}
                >
                  {tr.t('model.action.configureKey')}
                </Button>
              }
            />
            <SettingRow
              icon={<ProviderIcon provider="xai" size={18} />}
              title="xAI"
              description={apiKeyVaultDesc}
              actions={
                <Button
                  size="sm"
                  icon={<KeyVaultIcon size={14} />}
                  onClick={() => {
                    setSelectedKeyProvider('xai');
                    void runAction((b) => b.setScreenState('screen-model', 'key-unsaved')).catch(
                      handleError,
                    );
                  }}
                >
                  {tr.t('model.action.configureKey')}
                </Button>
              }
            />
            <SettingRow
              icon={<ProviderIcon provider="ollama" size={18} />}
              title="Ollama"
              description={localServerDesc}
              actions={
                <Button
                  size="sm"
                  icon={<ComputerVmIcon size={14} />}
                  onClick={() => {
                    setLocalKind('local-ollama');
                    setLocalUrl('http://127.0.0.1:11434/v1');
                    void runAction((b) =>
                      b.setScreenState('screen-model', 'local-custom-forms'),
                    ).catch(handleError);
                  }}
                >
                  {tr.t('model.action.setupLocal')}
                </Button>
              }
            />
            <SettingRow
              icon={<ProviderIcon provider="lmstudio" size={18} />}
              title="LM Studio"
              description={localServerDesc}
              actions={
                <Button
                  size="sm"
                  icon={<ComputerVmIcon size={14} />}
                  onClick={() => {
                    setLocalKind('local-lmstudio');
                    setLocalUrl('http://127.0.0.1:1234/v1');
                    void runAction((b) =>
                      b.setScreenState('screen-model', 'local-custom-forms'),
                    ).catch(handleError);
                  }}
                >
                  {tr.t('model.action.setupLocal')}
                </Button>
              }
            />
            <SettingRow
              icon={<ProviderIcon provider="custom" size={18} />}
              title={tr.t('model.provider.customGroup')}
              description={customDesc}
              actions={
                <Button
                  size="sm"
                  icon={<PlusIcon size={14} />}
                  onClick={() => {
                    void runAction((b) =>
                      b.setScreenState('screen-model', 'local-custom-forms'),
                    ).catch(handleError);
                  }}
                >
                  {tr.t('model.action.addCustom')}
                </Button>
              }
            />
          </Card>

          {renderAgentProfileCard()}
        </div>
      )}

      {/* Key Unsaved Form */}
      {activeState === 'key-unsaved' && (
        <Card data-layer="CloudApiKeyInlineForm" data-testid="model-key-unsaved-card">
          <SectionHeader
            icon={<ProviderIcon provider={resolveBrandProvider(selectedKeyProvider)} size={18} />}
            title={tr.t('model.action.configureKey')}
            subtitle={apiKeyVaultDesc}
          />
          <SettingRow
            icon={<ProviderIcon provider={resolveBrandProvider(selectedKeyProvider)} size={16} />}
            title={isRu ? 'Провайдер' : 'Provider'}
            actions={
              <SelectMenu<ProviderKind>
                ariaLabel={isRu ? 'Провайдер API-ключа' : 'API key provider'}
                value={selectedKeyProvider}
                onChange={setSelectedKeyProvider}
                options={[
                  {
                    value: 'normahub',
                    label: `${tr.t('model.provider.normahub')} (normahub.cc) · ${normahubBadge}`,
                  },
                  { value: 'openrouter', label: 'OpenRouter' },
                  { value: 'anthropic', label: 'Anthropic' },
                  { value: 'openai', label: 'OpenAI' },
                  { value: 'xai', label: 'xAI' },
                  { value: 'ollama-cloud', label: 'Ollama Cloud' },
                ]}
              />
            }
          />
          <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8, alignItems: 'center' }}>
            <div style={{ flex: '1 1 260px' }}>
              <SecretInput
                value={apiKeyDraft}
                onChange={(val) => {
                  setApiKeyDraft(val);
                  void runAction((b) => b.setUnsavedApiKeyDraft(val)).catch(handleError);
                }}
                placeholder={
                  selectedKeyProvider === 'normahub'
                    ? 'nr_hub_...'
                    : tr.t('oobe.ai.apiKeyPlaceholder')
                }
                ariaLabel="Unsaved API key input"
                data-testid="model-unsaved-key-input"
              />
            </div>
            {selectedKeyProvider === 'normahub' ? (
              <Button
                size="sm"
                icon={<GlobeIcon size={14} />}
                data-testid="model-key-form-normahub-oauth-btn"
                onClick={() => {
                  void runAction((b) => b.startNormahubOAuth()).catch(handleError);
                }}
              >
                {tr.t('model.action.signInBrowser')}
              </Button>
            ) : null}
            <Button
              size="sm"
              icon={<ExternalLinkIcon size={14} />}
              onClick={() => {
                void bridge
                  .openExternalUrl(getProviderKeyUrl(selectedKeyProvider))
                  .catch(handleError);
              }}
            >
              {tr.t('model.action.getKey')}
            </Button>
            <Button
              size="sm"
              variant="primary"
              icon={<CheckIcon size={14} />}
              disabled={!apiKeyDraft.trim()}
              data-testid="model-connect-key-btn"
              onClick={() => {
                void runAction((b) =>
                  b.connectApiKeyProvider(selectedKeyProvider, apiKeyDraft.trim()),
                )
                  .then(() => {
                    setApiKeyDraft('');
                    notifySuccess('toast.providerConnected');
                  })
                  .catch(handleError);
              }}
            >
              {tr.t('model.action.validateConnect')}
            </Button>
            <Button
              size="sm"
              data-testid="model-cancel-key-btn"
              onClick={() => {
                setApiKeyDraft('');
                void runAction(async (b) => {
                  await b.clearUnsavedApiKeyDraft();
                  return b.setScreenState(
                    'screen-model',
                    modelsState.activeProviderId ? 'configured' : 'unconfigured',
                  );
                }).catch(handleError);
              }}
            >
              {tr.t('common.cancel')}
            </Button>
          </div>
          <Card variant="alert">
            <div style={{ fontSize: 12.5, fontWeight: 650 }}>{tr.t('model.keyUnsaved.title')}</div>
            <div style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
              {tr.t('model.keyUnsaved.desc')}
            </div>
          </Card>
        </Card>
      )}

      {/* OAuth Pending */}
      {activeState === 'oauth-pending' && (
        <Card data-layer="OAuthPendingCard" data-testid="model-oauth-pending-card">
          <SectionHeader
            icon={<ProviderIcon provider="normahub" size={18} />}
            title={tr.t('model.provider.normahubOAuthTitle')}
            actions={
              <div style={{ display: 'inline-flex', alignItems: 'center', gap: 8 }}>
                {renderNormahubDiscountBadge()}
                <span style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
                  {tr.t('model.oauth.awaiting')} ·{' '}
                  <bdi dir="ltr">{modelsState.oauthExpiresInSec ?? 300}s</bdi>
                </span>
              </div>
            }
          />
          <SettingRow
            title={tr.t('model.oauth.inProgress')}
            description={tr.t('model.oauth.desc')}
            actions={
              <Button
                size="sm"
                onClick={() => {
                  void runAction((b) => b.cancelOAuth()).catch(handleError);
                }}
              >
                {tr.t('model.action.cancelSignIn')}
              </Button>
            }
          />
        </Card>
      )}

      {/* Configured View */}
      {activeState === 'configured' && (
        <div className="sen-screen-stack">
          <Card data-layer="AccountsCard_Configured" data-testid="model-accounts-configured">
            <SectionHeader
              icon={<KeyVaultIcon size={16} />}
              title={tr.t('model.accounts.title')}
              actions={
                <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
                  <Button
                    size="sm"
                    icon={<PlusIcon size={14} />}
                    data-testid="model-add-custom-btn"
                    onClick={() => {
                      void runAction((b) =>
                        b.setScreenState('screen-model', 'local-custom-forms'),
                      ).catch(handleError);
                    }}
                  >
                    {tr.t('model.action.addCustom')}
                  </Button>
                  <Button
                    size="sm"
                    data-testid="model-toggle-disconnected-btn"
                    onClick={() => {
                      setShowDisconnected((s) => !s);
                    }}
                  >
                    {tr.t('model.accounts.showDisconnected')}
                  </Button>
                </div>
              }
            />
            {visibleAccounts.map((acc) => {
              const statusText = acc.active
                ? tFallback(tr, 'model.statusActive', 'Active')
                : acc.connected
                  ? tFallback(tr, 'model.statusConnected', 'Connected')
                  : tFallback(tr, 'model.statusDisconnected', 'Disconnected');
              return (
                <div
                  key={acc.id}
                  className={['sen-provider-row', acc.active ? 'is-active' : ''].filter(Boolean).join(' ')}
                  data-testid={`provider-row-${acc.id}`}
                >
                  <span className="sen-row-icon" aria-hidden="true">
                    <ProviderIcon provider={resolveBrandProvider(acc.kind)} size={18} />
                  </span>
                  <div style={{ minWidth: 0, flex: '1 1 200px' }}>
                    <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                      <span style={{ fontSize: 13, fontWeight: 650 }}>{acc.displayName}</span>
                      {acc.kind === 'normahub' || acc.id === 'normahub'
                        ? renderNormahubDiscountBadge()
                        : null}
                      <span className="sen-home-status-line" style={{ marginTop: 0 }}>
                        <span
                          className={`sen-status-dot ${
                            acc.active || acc.connected
                              ? 'sen-status-dot--healthy'
                              : 'sen-status-dot--neutral'
                          }`}
                          aria-hidden="true"
                        />
                        <span>{statusText}</span>
                      </span>
                    </div>
                    <div style={{ fontSize: 11.5, color: 'var(--text-secondary)', marginTop: 2 }}>
                      {acc.maskedCredential ? (
                        <bdi dir="ltr" style={{ fontFamily: 'var(--font-mono)' }}>
                          {acc.maskedCredential}
                        </bdi>
                      ) : acc.baseUrl ? (
                        <bdi dir="ltr" style={{ fontFamily: 'var(--font-mono)' }}>
                          {acc.baseUrl}
                        </bdi>
                      ) : (
                        describeAuthMethod(acc.authMethod)
                      )}
                    </div>
                  </div>
                  <div style={{ display: 'inline-flex', gap: 6, flexWrap: 'wrap' }}>
                    {acc.connected && !acc.active ? (
                      <Button
                        size="sm"
                        variant="primary"
                        icon={<CheckIcon size={14} />}
                        onClick={() => {
                          void runAction((b) => b.activateProvider(acc.id))
                            .then(() => {
                              notifySuccess('toast.providerActivated');
                            })
                            .catch(handleError);
                        }}
                      >
                        {tr.t('common.activate')}
                      </Button>
                    ) : null}
                    {acc.connected && (acc.kind === 'custom-endpoint' || acc.authMethod === 'custom-endpoint') ? (
                      <Button
                        size="sm"
                        icon={<EditIcon size={14} />}
                        data-testid={`model-edit-custom-${acc.id}`}
                        onClick={() => {
                          openCustomProviderEditor(acc);
                        }}
                      >
                        {tFallback(tr, 'model.action.edit', 'Edit')}
                      </Button>
                    ) : null}
                    {acc.connected ? (
                      <Button
                        size="sm"
                        icon={<TrashIcon size={14} />}
                        onClick={() => {
                          void runAction((b) => b.removeProvider(acc.id))
                            .then(() => {
                              notifySuccess('toast.providerRemoved');
                            })
                            .catch(handleError);
                        }}
                      >
                        {tr.t('common.remove')}
                      </Button>
                    ) : acc.kind === 'normahub' || acc.id === 'normahub' ? (
                      <>
                        <Button
                          size="sm"
                          variant="primary"
                          icon={<GlobeIcon size={14} />}
                          data-testid="model-normahub-oauth-btn"
                          onClick={() => {
                            void runAction((b) => b.startNormahubOAuth()).catch(handleError);
                          }}
                        >
                          {tr.t('model.action.signInBrowser')}
                        </Button>
                        <Button
                          size="sm"
                          icon={<KeyVaultIcon size={14} />}
                          data-testid="model-normahub-key-btn"
                          onClick={() => {
                            setSelectedKeyProvider('normahub');
                            void runAction((b) =>
                              b.setScreenState('screen-model', 'key-unsaved'),
                            ).catch(handleError);
                          }}
                        >
                          {tr.t('model.action.configureKey')}
                        </Button>
                      </>
                    ) : (
                      <Button
                        size="sm"
                        icon={<CheckIcon size={14} />}
                        onClick={() => {
                          if (acc.authMethod === 'oauth-pkce') {
                            void runAction((b) => b.startNormahubOAuth()).catch(handleError);
                          } else if (acc.authMethod === 'api-key') {
                            setSelectedKeyProvider(acc.kind);
                            void runAction((b) =>
                              b.setScreenState('screen-model', 'key-unsaved'),
                            ).catch(handleError);
                          } else {
                            if (acc.kind === 'local-lmstudio') {
                              setLocalKind('local-lmstudio');
                              setLocalUrl('http://127.0.0.1:1234/v1');
                            } else if (acc.kind === 'local-ollama') {
                              setLocalKind('local-ollama');
                              setLocalUrl('http://127.0.0.1:11434/v1');
                            }
                            void runAction((b) =>
                              b.setScreenState('screen-model', 'local-custom-forms'),
                            ).catch(handleError);
                          }
                        }}
                      >
                        {tr.t('common.connect')}
                      </Button>
                    )}
                  </div>
                </div>
              );
            })}
          </Card>

          <Card data-layer="ModelConfigurationCard">
            <SectionHeader
              icon={<SparkleCpuIcon size={16} />}
              title={tr.t('model.config.title')}
              actions={
                <Button
                  size="sm"
                  icon={<RefreshIcon size={14} />}
                  disabled={fetchingModels}
                  data-testid="model-refresh-list-btn"
                  onClick={() => {
                    setFetchingModels(true);
                    void runAction((b) =>
                      b.fetchProviderModels(modelsState.activeProviderId ?? undefined),
                    )
                      .then(() => {
                        notifySuccess('toast.modelsRefreshed');
                      })
                      .catch(handleError)
                      .finally(() => {
                        setFetchingModels(false);
                      });
                  }}
                >
                  {fetchingModels ? tr.t('model.discovery.loading') : tr.t('model.discovery.refresh')}
                </Button>
              }
            />
            <SettingRow
              title={tr.t('model.config.primaryModel')}
              description={
                modelsState.modelsFetchError ??
                (modelSelectOptions.length === 0
                  ? tr.t('model.discovery.empty')
                  : tr.t('model.defaultModelDesc'))
              }
              actions={
                <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
                  <SelectMenu
                    ariaLabel={tr.t('model.config.primaryModel')}
                    placeholder={isRu ? 'Выбрать модель…' : 'Select model…'}
                    value={modelsState.primaryModelId}
                    options={modelSelectOptions}
                    searchable
                    data-testid="model-primary-select"
                    onChange={(primaryModelId) => {
                      setCustomPrimaryInput(primaryModelId);
                      void runAction((b) => b.setModelConfig({ primaryModelId }))
                        .then(() => {
                          notifySuccess('toast.modelUpdated');
                        })
                        .catch(handleError);
                    }}
                  />
                  <Button
                    size="sm"
                    onClick={() => {
                      setModelPickerOpen(true);
                    }}
                  >
                    {tr.t('common.open')}
                  </Button>
                </div>
              }
            />
            <SettingRow
              title={tr.t('model.discovery.customPlaceholder')}
              actions={
                <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
                  <TextInput
                    dir="ltr"
                    mono
                    ariaLabel={tr.t('model.discovery.customPlaceholder')}
                    placeholder={tr.t('model.discovery.customPlaceholder')}
                    value={customPrimaryInput}
                    data-testid="model-custom-primary-input"
                    onChange={setCustomPrimaryInput}
                  />
                  <Button
                    size="sm"
                    disabled={!customPrimaryInput.trim()}
                    data-testid="model-apply-custom-primary-btn"
                    onClick={() => {
                      const trimmed = customPrimaryInput.trim();
                      if (trimmed) {
                        void runAction((b) => b.setModelConfig({ primaryModelId: trimmed }))
                          .then(() => {
                            notifySuccess('toast.modelUpdated');
                          })
                          .catch(handleError);
                      }
                    }}
                  >
                    {tr.t('model.discovery.applyCustom')}
                  </Button>
                </div>
              }
            />
            <SettingRow
              title={tr.t('model.reasoningEffortLabel')}
              description={tFallback(
                tr,
                'model.reasoningEffortHint',
                'Adjust how deeply the model thinks before answering',
              )}
              actions={
                <SegmentedControl<ReasoningEffort>
                  ariaLabel={tr.t('model.reasoningEffortLabel')}
                  value={modelsState.reasoningEffort}
                  data-testid="model-reasoning-effort-control"
                  onChange={(reasoningEffort) => {
                    void runAction((b) => b.setModelConfig({ reasoningEffort }))
                      .then(() => {
                        notifySuccess('toast.modelUpdated');
                      })
                      .catch(handleError);
                  }}
                  options={reasoningEfforts}
                />
              }
            />
            <SettingRow
              title={isRu ? 'Автокомпакт контекста' : 'Auto-compact context'}
              description={
                isRu
                  ? 'Порог токенов, при котором история диалога сжимается автоматически (0 — выключено)'
                  : 'Token threshold at which conversation history compacts automatically (0 to disable)'
              }
              actions={
                <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
                  {(
                    [
                      { label: tr.t('common.off'), tokens: 0 },
                      { label: '50K', tokens: 50_000 },
                      { label: '100K', tokens: 100_000 },
                      { label: '150K', tokens: 150_000 },
                      { label: '250K', tokens: 250_000 },
                    ] as const
                  ).map((preset) => (
                    <Button
                      key={preset.tokens}
                      size="sm"
                      variant={currentAutoCompact === preset.tokens ? 'primary' : 'secondary'}
                      data-testid={`model-auto-compact-preset-${preset.tokens}`}
                      onClick={() => {
                        setAutoCompactInput(String(preset.tokens));
                        void runAction((b) =>
                          b.setModelConfig({ autoCompactTokens: preset.tokens }),
                        )
                          .then(() => {
                            notifySuccess('toast.settingsSaved');
                          })
                          .catch(handleError);
                      }}
                    >
                      {preset.label}
                    </Button>
                  ))}
                  <div style={{ width: 96 }}>
                    <TextInput
                      dir="ltr"
                      mono
                      ariaLabel={
                        isRu
                          ? 'Порог автокомпакта в токенах'
                          : 'Auto-compact threshold in tokens'
                      }
                      placeholder="250000"
                      value={autoCompactInput}
                      data-testid="model-auto-compact-input"
                      onChange={setAutoCompactInput}
                    />
                  </div>
                  <Button
                    size="sm"
                    data-testid="model-auto-compact-apply-btn"
                    onClick={() => {
                      const parsed = Number.parseInt(autoCompactInput.replace(/[^\d]/g, ''), 10);
                      const normalized = Number.isFinite(parsed)
                        ? parsed === 0
                          ? 0
                          : Math.min(2_000_000, Math.max(4_000, parsed))
                        : currentAutoCompact;
                      setAutoCompactInput(String(normalized));
                      void runAction((b) =>
                        b.setModelConfig({ autoCompactTokens: normalized }),
                      )
                        .then(() => {
                          notifySuccess('toast.settingsSaved');
                        })
                        .catch(handleError);
                    }}
                  >
                    {tr.t('common.apply')}
                  </Button>
                </div>
              }
            />
          </Card>

          <Card data-layer="BehaviorCard">
            <SectionHeader
              icon={<SlidersIcon size={16} />}
              title={tr.t('model.behavior.title')}
            />
            <SettingRow
              title={tr.t('model.behavior.vmInternet')}
              actions={
                <Switch
                  checked={modelsState.vmInternetEnabled}
                  label={tr.t('model.behavior.vmInternet')}
                  onChange={(vmInternetEnabled) => {
                    void runAction((b) => b.setModelConfig({ vmInternetEnabled }))
                      .then(() => {
                        notifySuccess('toast.settingsSaved');
                      })
                      .catch(handleError);
                  }}
                />
              }
            />
            <SettingRow
              title={tr.t('model.behavior.autoApproveCmds')}
              actions={
                <Switch
                  checked={modelsState.autoApproveVmCommands}
                  label={tr.t('model.behavior.autoApproveCmds')}
                  onChange={(autoApproveVmCommands) => {
                    void runAction((b) => b.setModelConfig({ autoApproveVmCommands }))
                      .then(() => {
                        notifySuccess('toast.settingsSaved');
                      })
                      .catch(handleError);
                  }}
                />
              }
            />
            <SettingRow
              title={tr.t('model.dailyQuotaLabel')}
              actions={
                <div style={{ display: 'inline-flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                  <SelectMenu
                    ariaLabel={tr.t('model.dailyQuotaLabel')}
                    value={quotaPreset}
                    data-testid="model-quota-select"
                    options={[
                      { value: '0', label: tr.t('model.behavior.quotaUnlimited') },
                      { value: '500', label: isRu ? '500 / день' : '500 / day' },
                      { value: '1000', label: isRu ? '1 000 / день' : '1,000 / day' },
                      { value: 'custom', label: tr.t('model.behavior.quotaCustom') },
                    ]}
                    onChange={(val) => {
                      const nextLimit =
                        val === '0' ? 0 : val === '500' ? 500 : val === '1000' ? 1000 : 250;
                      void runAction((b) => b.setModelConfig({ dailyQuotaLimit: nextLimit }))
                        .then(() => {
                          notifySuccess('toast.settingsSaved');
                        })
                        .catch(handleError);
                    }}
                  />
                  <Stepper
                    ariaLabel={tr.t('model.dailyQuotaLabel')}
                    value={modelsState.dailyQuotaLimit}
                    min={0}
                    max={100000}
                    step={50}
                    unit={isRu ? 'запр.' : 'req'}
                    onChange={(next) => {
                      const clamped = next > 0 && next < 10 ? 10 : next;
                      void runAction((b) => b.setModelConfig({ dailyQuotaLimit: clamped }))
                        .then(() => {
                          notifySuccess('toast.settingsSaved');
                        })
                        .catch(handleError);
                    }}
                  />
                  <span style={{ fontSize: 12, color: 'var(--text-secondary)', fontFamily: 'var(--font-mono)' }}>
                    <bdi dir="ltr">
                      {modelsState.dailyRequestsUsed} / {modelsState.dailyQuotaLimit}
                    </bdi>
                  </span>
                </div>
              }
            />
          </Card>

          {renderAgentProfileCard()}
        </div>
      )}

      {/* Local Health & Alt Port */}
      {activeState === 'local-health' && (
        <Card data-testid="model-local-health-card">
          <SectionHeader
            icon={<ActivityIcon size={16} />}
            title={tr.t('model.localHealth.title')}
            subtitle={tr.t('model.localHealth.desc')}
            actions={
              <Badge tone="warning">{tr.t('model.localHealth.altPort')}</Badge>
            }
          />
          <SettingRow
            icon={<ProviderIcon provider="lmstudio" size={18} />}
            title={tr.t('model.localHealth.title')}
            description={
              modelsState.modelsFetchError
                ? modelsState.modelsFetchError
                : modelsState.availableModels.length > 0
                  ? modelsState.availableModels.map((m) => m.displayName || m.id).join(', ')
                  : tr.t('model.discovery.empty')
            }
            actions={
              <div style={{ display: 'inline-flex', gap: 6, flexWrap: 'wrap' }}>
                <Button
                  size="sm"
                  variant="primary"
                  icon={<CheckIcon size={14} />}
                  data-testid="model-adopt-alt-port-btn"
                  onClick={() => {
                    void runAction((b) =>
                      b.connectLocalProvider('local-lmstudio', 'http://127.0.0.1:1235/v1'),
                    )
                      .then(() => {
                        notifySuccess('toast.providerConnected');
                      })
                      .catch(handleError);
                  }}
                >
                  {tr.t('model.action.adoptEndpoint')}
                </Button>
                <Button
                  size="sm"
                  icon={<RefreshIcon size={14} />}
                  disabled={fetchingModels}
                  onClick={() => {
                    setFetchingModels(true);
                    void runAction((b) =>
                      b.fetchProviderModels(modelsState.activeProviderId ?? 'local-lmstudio'),
                    )
                      .then(() => {
                        notifySuccess('toast.modelsRefreshed');
                      })
                      .catch(handleError)
                      .finally(() => {
                        setFetchingModels(false);
                      });
                  }}
                >
                  {fetchingModels ? tr.t('model.discovery.loading') : tr.t('model.action.reloadModels')}
                </Button>
              </div>
            }
          />
        </Card>
      )}

      {/* Quota & Eval Summary */}
      {activeState === 'quota-eval' && (
        <div className="sen-screen-stack">
          <Card variant="alert" data-testid="model-quota-reached-card">
            <SectionHeader
              icon={<WarningTriangleIcon size={16} />}
              title={tr.t('model.quota.reachedTitle')}
              subtitle={tr.t('model.quota.reachedDesc')}
              actions={
                <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--text-secondary)', fontFamily: 'var(--font-mono)' }}>
                  <bdi dir="ltr">
                    {modelsState.dailyQuotaLimit || 500} / {modelsState.dailyQuotaLimit || 500}
                  </bdi>
                </span>
              }
            />
            <SettingRow
              title={tr.t('memory.reflection.title')}
              actions={
                <span style={{ fontSize: 12, color: 'var(--text-secondary)', fontFamily: 'var(--font-mono)' }}>
                  <bdi dir="ltr">
                    {modelsState.backgroundMemoryHourUsed} / {modelsState.backgroundMemoryHourLimit} hr
                  </bdi>
                </span>
              }
            />
          </Card>

          {renderAgentProfileCard()}
        </div>
      )}

      {/* VM Internet Off */}
      {activeState === 'vm-internet-off' && (
        <Card data-testid="model-vm-internet-off-card">
          <SectionHeader
            icon={<GlobeIcon size={16} />}
            title={tr.t('model.vmInternetOff.title')}
            subtitle={tr.t('model.vmInternetOff.desc')}
          />
          <SettingRow
            title={tr.t('model.behavior.vmInternet')}
            description={
              isRu
                ? 'Разрешить виртуальному компьютеру доступ в интернет'
                : 'Allow the virtual computer to reach the internet'
            }
            actions={
              <Switch
                checked={modelsState.vmInternetEnabled}
                label={tr.t('model.behavior.vmInternet')}
                onChange={(vmInternetEnabled) => {
                  void runAction((b) => b.setModelConfig({ vmInternetEnabled }))
                    .then(() => {
                      notifySuccess('toast.settingsSaved');
                    })
                    .catch(handleError);
                }}
              />
            }
          />
        </Card>
      )}

      {/* Local & Custom Endpoint Forms */}
      {activeState === 'local-custom-forms' && (
        <div className="sen-screen-stack">
          <Card data-layer="LocalServerInlineForm" data-testid="model-local-form-card">
            <SectionHeader
              icon={
                <ProviderIcon
                  provider={
                    localKind === 'local-lmstudio'
                      ? 'lmstudio'
                      : localKind === 'local-ollama'
                        ? 'ollama'
                        : 'custom'
                  }
                  size={18}
                />
              }
              title={localServerDesc}
              actions={
                <Button
                  size="sm"
                  icon={<ExternalLinkIcon size={14} />}
                  onClick={() => {
                    void bridge.openExternalUrl('https://ollama.com/download').catch(handleError);
                  }}
                >
                  {tr.t('model.action.downloadServer')}
                </Button>
              }
            />
            <SettingRow
              title={tr.t('model.serverRuntime')}
              actions={
                <SegmentedControl<'local-ollama' | 'local-lmstudio' | 'local-omniroute'>
                  ariaLabel={tr.t('model.serverRuntime')}
                  value={localKind}
                  onChange={(kind) => {
                    setLocalKind(kind);
                    setLocalUrl(
                      kind === 'local-lmstudio'
                        ? 'http://127.0.0.1:1234/v1'
                        : kind === 'local-omniroute'
                          ? 'http://127.0.0.1:20128/v1'
                          : 'http://127.0.0.1:11434/v1',
                    );
                  }}
                  options={[
                    { value: 'local-ollama', label: 'Ollama' },
                    { value: 'local-lmstudio', label: 'LM Studio' },
                    { value: 'local-omniroute', label: 'OmniRoute' },
                  ]}
                />
              }
            />
            <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8, alignItems: 'center' }}>
              <div style={{ flex: '1 1 260px' }}>
                <TextInput
                  mono
                  dir="ltr"
                  ariaLabel={tr.t('oobe.ai.endpointPlaceholder')}
                  placeholder="http://127.0.0.1:11434/v1"
                  value={localUrl}
                  onChange={setLocalUrl}
                />
              </div>
              <Button
                size="sm"
                variant="primary"
                icon={<CheckIcon size={14} />}
                disabled={!localUrl.trim()}
                onClick={() => {
                  void runAction((b) => b.connectLocalProvider(localKind, localUrl.trim()))
                    .then(() => {
                      notifySuccess('toast.providerConnected');
                    })
                    .catch(handleError);
                }}
              >
                {tr.t('common.connect')}
              </Button>
            </div>
          </Card>

          <Card data-layer="CustomEndpointInlineForm" data-testid="model-custom-form-card">
            <SectionHeader
              icon={<ProviderIcon provider="custom" size={18} />}
              title={tr.t('model.customForm.title')}
              subtitle={customDesc}
            />
            <div className="sen-grid-2">
              <TextInput
                ariaLabel={tr.t('model.customForm.displayNameLabel')}
                placeholder={tr.t('model.customForm.namePlaceholder')}
                value={customName}
                onChange={setCustomName}
              />
              <TextInput
                mono
                dir="ltr"
                ariaLabel={tr.t('model.customForm.baseUrlLabel')}
                placeholder={tr.t('model.customForm.urlPlaceholder')}
                value={customUrl}
                onChange={setCustomUrl}
              />
              <SelectMenu<ProtocolFamily>
                ariaLabel={tr.t('model.customForm.protocolLabel')}
                value={customProtocol}
                data-testid="model-custom-protocol-select"
                onChange={setCustomProtocol}
                options={[
                  { value: 'auto', label: tr.t('model.customForm.protocolAuto') },
                  { value: 'chat-completions', label: tr.t('model.customForm.protocolChat') },
                  { value: 'responses', label: tr.t('model.customForm.protocolResponses') },
                ]}
              />
              <TextInput
                mono
                dir="ltr"
                ariaLabel={tr.t('model.customForm.modelIdLabel')}
                placeholder={tr.t('model.customForm.modelPlaceholder')}
                value={customModelId}
                onChange={setCustomModelId}
              />
            </div>
            <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8, alignItems: 'center' }}>
              <div style={{ flex: '1 1 240px' }}>
                <SecretInput
                  ariaLabel={tr.t('model.customForm.apiKeyLabel')}
                  placeholder={tr.t('model.customForm.keyPlaceholder')}
                  value={customApiKey}
                  onChange={setCustomApiKey}
                />
              </div>
              <Button
                size="sm"
                variant="primary"
                icon={<CheckIcon size={14} />}
                disabled={!customUrl.trim()}
                data-testid="model-custom-connect-btn"
                onClick={() => {
                  void runAction((b) =>
                    b.connectCustomEndpoint({
                      displayName: customName,
                      baseUrl: customUrl.trim(),
                      protocol: customProtocol,
                      modelId: customModelId,
                      apiKey: customApiKey,
                    }),
                  )
                    .then(() => {
                      setCustomName('');
                      setCustomUrl('');
                      setCustomModelId('');
                      setCustomApiKey('');
                      notifySuccess('toast.providerConnected');
                    })
                    .catch(handleError);
                }}
              >
                {tr.t('model.action.validateConnect')}
              </Button>
            </div>
          </Card>
        </div>
      )}

      <ModalSheet
        open={editingCustomId !== null}
        title={tFallback(tr, 'model.customForm.editTitle', 'Edit Custom Provider')}
        onClose={closeCustomProviderEditor}
        maxWidthPx={540}
        data-testid="model-custom-edit-modal"
        footer={
          <div style={{ display: 'inline-flex', alignItems: 'center', gap: 8 }}>
            <Button
              size="sm"
              data-testid="model-custom-edit-cancel"
              onClick={closeCustomProviderEditor}
            >
              {tr.t('common.cancel')}
            </Button>
            <Button
              size="sm"
              variant="primary"
              icon={<CheckIcon size={14} />}
              disabled={!editCustomUrl.trim() || savingCustomEdit}
              data-testid="model-custom-edit-save"
              onClick={() => {
                if (!editingCustomId || !editCustomUrl.trim()) return;
                const targetId = editingCustomId;
                setSavingCustomEdit(true);
                void runAction(async (b) => {
                  await b.connectCustomEndpoint({
                    id: targetId,
                    displayName: editCustomName.trim(),
                    baseUrl: editCustomUrl.trim(),
                    protocol: editCustomProtocol,
                    modelId: editCustomModelId.trim(),
                    apiKey: editCustomApiKey.trim(),
                  });
                  return b.fetchProviderModels(targetId);
                })
                  .then(() => {
                    closeCustomProviderEditor();
                    notifySuccess('toast.providerConnected');
                  })
                  .catch(handleError)
                  .finally(() => {
                    setSavingCustomEdit(false);
                  });
              }}
            >
              {tFallback(tr, 'model.customForm.saveChanges', 'Save & Refresh Models')}
            </Button>
          </div>
        }
      >
        <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
          <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
            <label style={{ fontSize: 12, fontWeight: 600 }}>
              {tFallback(tr, 'model.customForm.displayNameLabel', 'Display Name')}
            </label>
            <TextInput
              ariaLabel={tFallback(tr, 'model.customForm.displayNameLabel', 'Display Name')}
              placeholder={tr.t('model.customForm.namePlaceholder')}
              value={editCustomName}
              data-testid="model-custom-edit-name"
              onChange={setEditCustomName}
            />
          </div>
          <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
            <label style={{ fontSize: 12, fontWeight: 600 }}>
              {tFallback(tr, 'model.customForm.baseUrlLabel', 'Base URL')}
            </label>
            <TextInput
              mono
              dir="ltr"
              ariaLabel={tFallback(tr, 'model.customForm.baseUrlLabel', 'Base URL')}
              placeholder={tr.t('model.customForm.urlPlaceholder')}
              value={editCustomUrl}
              data-testid="model-custom-edit-url"
              onChange={setEditCustomUrl}
            />
          </div>
          <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
            <label style={{ fontSize: 12, fontWeight: 600 }}>
              {tFallback(tr, 'model.customForm.protocolLabel', 'Wire Protocol')}
            </label>
            <SelectMenu<ProtocolFamily>
              ariaLabel={tFallback(tr, 'model.customForm.protocolLabel', 'Wire Protocol')}
              value={editCustomProtocol}
              data-testid="model-custom-edit-protocol"
              onChange={setEditCustomProtocol}
              options={[
                { value: 'auto', label: tr.t('model.customForm.protocolAuto') },
                { value: 'chat-completions', label: tr.t('model.customForm.protocolChat') },
                { value: 'responses', label: tr.t('model.customForm.protocolResponses') },
              ]}
            />
          </div>
          <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
            <label style={{ fontSize: 12, fontWeight: 600 }}>
              {tFallback(tr, 'model.customForm.modelIdLabel', 'Default / Manual Model ID')}
            </label>
            <TextInput
              mono
              dir="ltr"
              ariaLabel={tFallback(tr, 'model.customForm.modelIdLabel', 'Default / Manual Model ID')}
              placeholder={tr.t('model.customForm.modelPlaceholder')}
              value={editCustomModelId}
              data-testid="model-custom-edit-model"
              onChange={setEditCustomModelId}
            />
          </div>
          <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
            <label style={{ fontSize: 12, fontWeight: 600 }}>
              {tFallback(tr, 'model.customForm.apiKeyLabel', 'API Key')}
            </label>
            <SecretInput
              ariaLabel={tFallback(tr, 'model.customForm.apiKeyLabel', 'API Key')}
              placeholder={tFallback(
                tr,
                'model.customForm.keepKeyPlaceholder',
                'Enter new API key (leave blank to keep current)',
              )}
              value={editCustomApiKey}
              data-testid="model-custom-edit-key"
              onChange={setEditCustomApiKey}
            />
          </div>
        </div>
      </ModalSheet>

      <SearchablePicker
        open={modelPickerOpen}
        title={tr.t('model.config.primaryModel')}
        selectedId={modelsState.primaryModelId}
        items={modelsState.availableModels.map((m) => ({
          id: m.id,
          label: m.displayName,
          keywords: `${m.id} ${m.providerLabel} ${m.tier}`,
          badge: m.providerLabel,
        }))}
        onSelect={(primaryModelId) => {
          void runAction((b) => b.setModelConfig({ primaryModelId }))
            .then(() => {
              notifySuccess('toast.modelUpdated');
            })
            .catch(handleError);
        }}
        onClose={() => {
          setModelPickerOpen(false);
        }}
      />
    </div>
  );
}
