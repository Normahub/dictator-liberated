import { useMemo, useState, type ReactNode } from 'react';
import { createTranslator, getDirection, type TranslationKey, type Translator } from '@dictator-liberated/i18n';
import {
  SCREEN_STATE_INVENTORY,
  useBridge,
  type AppSnapshot,
  type HostMcpServer,
  type PluginsStateId,
  type PolicyRuleDecision,
} from '../../bridge';
import {
  ActivityIcon,
  Badge,
  Button,
  CalendarIcon,
  Card,
  CheckCircleIcon,
  CodeIcon,
  ComputerVmIcon,
  DownloadErrorBanner,
  FolderIcon,
  GlobeIcon,
  HardDriveIcon,
  HistoryIcon,
  HostDesktopIcon,
  KeyVaultIcon,
  LinkIcon,
  MemoryBrainIcon,
  Meter,
  MicIcon,
  PackageIcon,
  PluginPuzzleIcon,
  PlusIcon,
  RefreshIcon,
  SearchIcon,
  SectionHeader,
  SegmentedControl,
  SettingRow,
  ShieldCheckIcon,
  SlidersIcon,
  StopSquareIcon,
  Tabs,
  TextInput,
  TrashIcon,
  UpdatesDownloadIcon,
  VolumeIcon,
  WarningTriangleIcon,
  WrenchIcon,
} from '../../components/ui';
import '../s01_s08_styles.css';
import {
  isComponentStrictlyInstalled,
  resolveComponentKindFromAddonId,
} from '../../utils/downloadErrors';

const CORE_VM_ADDON_IDS = new Set(['toolbox', 'deep-memory']);

function isCoreVmAddon(addon: { readonly id: string; readonly required?: boolean }): boolean {
  return Boolean(addon.required) || CORE_VM_ADDON_IDS.has(addon.id);
}

type McpFormMode = 'http' | 'stdio' | 'json';

interface McpServerFormInput {
  readonly id: string;
  readonly transport: 'streamable-http' | 'stdio';
  readonly url?: string | null;
  readonly command?: string | null;
  readonly args?: readonly string[];
  readonly authToken?: string | null;
  readonly headers?: Readonly<Record<string, string>>;
  readonly env?: Readonly<Record<string, string>>;
}

interface McpServerTestResult {
  readonly ok: boolean;
  readonly transport: string;
  readonly statusMessage: string;
  readonly toolsCount: number;
  readonly toolNames: readonly string[];
}

type ExtendedHostMcpServer = HostMcpServer & {
  readonly url?: string | null;
  readonly command?: string | null;
  readonly hasAuthToken?: boolean;
  readonly envKeys?: readonly string[];
  readonly headerKeys?: readonly string[];
};

type ExtendedMcpBridge = {
  importMcpServer: (spec: string | McpServerFormInput) => Promise<AppSnapshot>;
  testMcpServer?: (spec: string | McpServerFormInput) => Promise<McpServerTestResult>;
};

function parseHeaderLines(raw: string): Record<string, string> {
  const result: Record<string, string> = {};
  for (const line of raw.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed || trimmed.startsWith('#')) continue;
    const colonIdx = trimmed.indexOf(':');
    if (colonIdx <= 0) continue;
    const key = trimmed.slice(0, colonIdx).trim();
    const value = trimmed.slice(colonIdx + 1).trim();
    if (key && value) {
      result[key] = value;
    }
  }
  return result;
}

function parseEnvLines(raw: string): Record<string, string> {
  const result: Record<string, string> = {};
  for (const line of raw.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed || trimmed.startsWith('#')) continue;
    const eqIdx = trimmed.indexOf('=');
    if (eqIdx <= 0) continue;
    const key = trimmed.slice(0, eqIdx).trim();
    let value = trimmed.slice(eqIdx + 1).trim();
    if (
      (value.startsWith('"') && value.endsWith('"') && value.length >= 2) ||
      (value.startsWith("'") && value.endsWith("'") && value.length >= 2)
    ) {
      value = value.slice(1, -1);
    }
    if (key) {
      result[key] = value;
    }
  }
  return result;
}

function splitCommandLine(raw: string): { command: string; args: string[] } {
  const tokens: string[] = [];
  let current = '';
  let quote: '"' | "'" | null = null;
  let escaping = false;

  for (let i = 0; i < raw.length; i += 1) {
    const ch = raw[i];
    if (ch === undefined) continue;
    if (escaping) {
      current += ch;
      escaping = false;
      continue;
    }
    if (ch === '\\' && quote !== "'") {
      escaping = true;
      continue;
    }
    if (quote) {
      if (ch === quote) {
        quote = null;
      } else {
        current += ch;
      }
      continue;
    }
    if (ch === '"' || ch === "'") {
      quote = ch;
      continue;
    }
    if (/\s/.test(ch)) {
      if (current.length > 0) {
        tokens.push(current);
        current = '';
      }
      continue;
    }
    current += ch;
  }
  if (current.length > 0) {
    tokens.push(current);
  }
  const [command = '', ...args] = tokens;
  return { command, args };
}

function slugifyMcpId(raw: string): string {
  return raw
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 48);
}

function deriveMcpServerId(
  mode: 'http' | 'stdio',
  explicitId: string,
  urlOrCmd: string,
): string {
  const explicit = slugifyMcpId(explicitId.trim());
  if (explicit) return explicit;

  if (mode === 'http') {
    try {
      const parsed = new URL(urlOrCmd.trim());
      const host = parsed.hostname.replace(/^www\./, '').replace(/^mcp\./, '');
      const firstPart = host.split('.')[0] ?? host;
      return slugifyMcpId(firstPart) || 'custom-http-mcp';
    } catch {
      return slugifyMcpId(urlOrCmd) || 'custom-http-mcp';
    }
  }

  const { command, args } = splitCommandLine(urlOrCmd.trim());
  const pkgToken = args.find((a) => !a.startsWith('-'));
  if (pkgToken) {
    const withoutScope = pkgToken.includes('/') ? pkgToken.split('/').pop() ?? pkgToken : pkgToken;
    const cleaned = withoutScope.replace(/@[^@]+$/, '').replace(/^server-/, '').replace(/^mcp-/, '');
    const slug = slugifyMcpId(cleaned);
    if (slug) return slug;
  }
  const baseCmd = command.split(/[\\/]/).pop() ?? command;
  return slugifyMcpId(baseCmd) || 'custom-stdio-mcp';
}

const ADDON_14_STAGES = [
  'waiting',
  'stopping',
  'preparing',
  'booting',
  'network',
  'installing',
  'env',
  'pip',
  'model',
  'service',
  'verifying',
  'snapshotting',
  'restarting',
  'done',
] as const;

function resolveStageLabel(stage: string, tr: Translator): string {
  const normalized = stage.trim().toLowerCase();
  const isRu = tr.locale === 'ru';
  const keyMap: Record<string, TranslationKey> = {
    waiting: 'plugins.install.stage.waiting',
    stopping: 'plugins.install.stage.stopping',
    preparing: 'plugins.install.stage.preparing',
    booting: 'plugins.install.stage.booting',
    network: 'plugins.install.stage.network',
    installing: 'plugins.install.stage.installing',
    env: 'plugins.install.stage.environment',
    environment: 'plugins.install.stage.environment',
    pip: 'plugins.install.stage.pip',
    model: 'plugins.install.stage.model',
    service: 'plugins.install.stage.service',
    restarting: 'plugins.install.stage.restarting',
    done: 'plugins.install.stage.done',
    failed: 'plugins.install.stage.failed',
    cancelled: 'plugins.install.stage.cancelled',
    canceled: 'plugins.install.stage.cancelled',
  };
  const key = keyMap[normalized];
  if (key) return tr.t(key);
  if (normalized === 'verifying') return isRu ? 'Проверка' : 'Verifying';
  if (normalized === 'snapshotting') return isRu ? 'Снимок' : 'Snapshotting';
  return stage;
}

function formatInstallLogLine(line: string, tr: Translator): string {
  if (/queued\s*[—–-]\s*waiting for workspace to reach ready/i.test(line)) {
    return tr.t('plugins.install.queuedMessage');
  }
  return line;
}

type VisiblePluginsTab = 'vm-add-ons' | 'apps';

function tabForPluginsState(state: PluginsStateId): VisiblePluginsTab {
  switch (state) {
    case 'host-mcp':
      return 'apps';
    case 'recommendations':
    case 'ai-addons':
    case 'vm-integrations':
    case 'install-progress':
    case 'failure-backoff':
      return 'vm-add-ons';
  }
}

function resolvePluginsStateLabel(state: PluginsStateId, tr: Translator): string {
  switch (state) {
    case 'recommendations':
      return tr.t('plugins.tab.forYou');
    case 'vm-integrations':
      return tr.t('plugins.tab.services');
    case 'host-mcp':
      return tr.t('plugins.tab.apps');
    case 'ai-addons':
      return tr.t('plugins.tab.addons');
    case 'install-progress':
      return tr.t('plugins.tab.vmAddons');
    case 'failure-backoff':
      return tr.t('plugins.backoff.scheduleTitle');
  }
}

function isDebugEnabled(propOverride?: boolean): boolean {
  if (propOverride !== undefined) return propOverride;
  if (!import.meta.env.DEV || typeof window === 'undefined') return false;
  return new URLSearchParams(window.location.search).get('debug') === '1';
}

function getAddonIcon(id: string, name: string): ReactNode {
  const key = `${id} ${name}`.toLowerCase();
  if (key.includes('toolbox')) return <WrenchIcon size={16} />;
  if (key.includes('memory')) return <MemoryBrainIcon size={16} />;
  if (key.includes('whisper')) return <MicIcon size={16} />;
  if (key.includes('voice') || key.includes('tts') || key.includes('audio')) return <VolumeIcon size={16} />;
  if (key.includes('dev') || key.includes('code') || key.includes('kit')) return <CodeIcon size={16} />;
  if (key.includes('browser') || key.includes('web') || key.includes('chrome')) return <GlobeIcon size={16} />;
  if (key.includes('search') || key.includes('file')) return <SearchIcon size={16} />;
  if (key.includes('desktop') || key.includes('xfce')) return <ComputerVmIcon size={16} />;
  return <PackageIcon size={16} />;
}

function getAddonDescription(id: string, name: string, tr: Translator): string {
  const key = `${id} ${name}`.toLowerCase();
  if (key.includes('whisper')) return tr.t('plugins.desc.whisper');
  if (key.includes('voice') || key.includes('tts')) return tr.t('plugins.desc.voice');
  if (key.includes('toolbox')) return tr.t('plugins.desc.toolbox');
  if (key.includes('dev') || key.includes('code')) return tr.t('plugins.desc.dev');
  if (key.includes('browser') || key.includes('web')) return tr.t('plugins.desc.browser');
  if (key.includes('search') || key.includes('file')) return tr.t('plugins.desc.search');
  if (key.includes('memory')) return tr.t('plugins.desc.memory');
  if (key.includes('desktop') || key.includes('xfce')) return tr.t('plugins.desc.desktop');
  return tr.t('plugins.desc.default');
}

function getMcpServerIcon(id: string, name: string): ReactNode {
  const key = `${id} ${name}`.toLowerCase();
  if (key.includes('host-apps') || key.includes('desktop')) return <HostDesktopIcon size={16} />;
  if (key.includes('file')) return <FolderIcon size={16} />;
  if (key.includes('browser') || key.includes('playwright')) return <GlobeIcon size={16} />;
  if (key.includes('blender') || key.includes('ide') || key.includes('code')) return <CodeIcon size={16} />;
  if (key.includes('calendar')) return <CalendarIcon size={16} />;
  if (key.includes('search')) return <SearchIcon size={16} />;
  if (key.includes('memory')) return <MemoryBrainIcon size={16} />;
  return <LinkIcon size={16} />;
}

function formatSizeBadge(sizeLabel: string): string {
  const trimmed = sizeLabel.trim();
  if (!trimmed) return '';
  return trimmed.startsWith('~') ? trimmed : `~${trimmed}`;
}

export interface PluginsCatalogScreenProps {
  readonly debugStates?: boolean;
}

export function PluginsCatalogScreen({ debugStates }: PluginsCatalogScreenProps = {}) {
  const { bridge, snapshot, runAction, pushToast } = useBridge();
  const tr = useMemo(() => createTranslator(snapshot.locale), [snapshot.locale]);
  const dir = getDirection(snapshot.locale);
  const isRu = snapshot.locale === 'ru';
  const showDebugBar = isDebugEnabled(debugStates);

  const handleActionError = (err: unknown) => {
    pushToast({
      id: `plugins-err-${Date.now()}`,
      text: err instanceof Error ? err.message : String(err),
      tone: 'error',
    });
  };

  const activeState = snapshot.activeStates['screen-plugins'];
  const activeTab = tabForPluginsState(activeState);
  const plugins = snapshot.plugins;

  const [catalogFilter, setCatalogFilter] = useState('');
  const [mcpMode, setMcpMode] = useState<McpFormMode>('http');
  const [mcpServerId, setMcpServerId] = useState('');
  const [mcpUrl, setMcpUrl] = useState('');
  const [mcpAuthToken, setMcpAuthToken] = useState('');
  const [mcpHeadersText, setMcpHeadersText] = useState('');
  const [mcpCommandLine, setMcpCommandLine] = useState('');
  const [mcpEnvText, setMcpEnvText] = useState('');
  const [mcpJsonSpec, setMcpJsonSpec] = useState('');
  const [mcpTesting, setMcpTesting] = useState(false);
  const [mcpSubmitting, setMcpSubmitting] = useState(false);
  const [mcpTestResult, setMcpTestResult] = useState<McpServerTestResult | null>(null);
  const [testingSavedServerId, setTestingSavedServerId] = useState<string | null>(null);
  const [savedServerTestResults, setSavedServerTestResults] = useState<
    Record<string, McpServerTestResult>
  >({});
  const [installLogExpanded, setInstallLogExpanded] = useState(true);

  const query = catalogFilter.trim().toLowerCase();

  const filteredMcpServers = useMemo(() => {
    if (!query) return plugins.hostMcpServers;
    return plugins.hostMcpServers.filter(
      (srv) =>
        srv.name.toLowerCase().includes(query) ||
        srv.id.toLowerCase().includes(query) ||
        srv.transport.toLowerCase().includes(query),
    );
  }, [plugins.hostMcpServers, query]);

  const allAddons = useMemo(() => {
    return plugins.vmAddons.filter((a) =>
      !query ? true : a.name.toLowerCase().includes(query) || a.id.toLowerCase().includes(query),
    );
  }, [plugins.vmAddons, query]);

  const handleTabChange = (tab: VisiblePluginsTab) => {
    if (tab === 'apps') {
      void runAction((b) => b.setScreenState('screen-plugins', 'host-mcp')).catch(handleActionError);
    } else {
      void runAction((b) => b.setScreenState('screen-plugins', 'install-progress')).catch(
        handleActionError,
      );
    }
  };

  const activeInstall = plugins.activeInstall;
  const hostAppsServer = plugins.hostMcpServers[0];
  const failedAddons = useMemo(
    () =>
      plugins.vmAddons.filter(
        (a) =>
          !isComponentStrictlyInstalled(a, a.installed) &&
          activeInstall?.addonId !== a.id &&
          Boolean(a.backoffNote || a.failureAttempts > 0),
      ),
    [plugins.vmAddons, activeInstall?.addonId],
  );

  const buildMcpPayload = (): string | McpServerFormInput | null => {
    if (mcpMode === 'http') {
      const url = mcpUrl.trim();
      if (!url) return null;
      const headers = parseHeaderLines(mcpHeadersText);
      const authToken = mcpAuthToken.trim();
      return {
        id: deriveMcpServerId('http', mcpServerId, url),
        transport: 'streamable-http',
        url,
        ...(authToken ? { authToken } : {}),
        ...(Object.keys(headers).length > 0 ? { headers } : {}),
      };
    }
    if (mcpMode === 'stdio') {
      const rawCmd = mcpCommandLine.trim();
      if (!rawCmd) return null;
      const { command, args } = splitCommandLine(rawCmd);
      if (!command) return null;
      const env = parseEnvLines(mcpEnvText);
      return {
        id: deriveMcpServerId('stdio', mcpServerId, rawCmd),
        transport: 'stdio',
        command,
        args,
        ...(Object.keys(env).length > 0 ? { env } : {}),
      };
    }
    const rawJson = mcpJsonSpec.trim();
    return rawJson.length > 0 ? rawJson : null;
  };

  const canSubmitMcpForm = useMemo(() => {
    if (mcpMode === 'http') return mcpUrl.trim().length > 0;
    if (mcpMode === 'stdio') return splitCommandLine(mcpCommandLine.trim()).command.length > 0;
    return mcpJsonSpec.trim().length > 0;
  }, [mcpMode, mcpUrl, mcpCommandLine, mcpJsonSpec]);

  const handleTestMcpForm = async () => {
    const payload = buildMcpPayload();
    if (!payload || mcpTesting) return;
    setMcpTesting(true);
    setMcpTestResult(null);
    try {
      const mcpBridge = bridge as unknown as ExtendedMcpBridge;
      if (!mcpBridge.testMcpServer) {
        setMcpTestResult({
          ok: false,
          transport: mcpMode === 'stdio' ? 'stdio' : 'streamable-http',
          statusMessage: isRu
            ? 'Проверка подключения недоступна в текущем режиме'
            : 'Connection test is unavailable in the current bridge mode',
          toolsCount: 0,
          toolNames: [],
        });
        return;
      }
      const res = await mcpBridge.testMcpServer(payload);
      setMcpTestResult(res);
    } catch (err) {
      setMcpTestResult({
        ok: false,
        transport: mcpMode === 'stdio' ? 'stdio' : 'streamable-http',
        statusMessage: err instanceof Error ? err.message : String(err),
        toolsCount: 0,
        toolNames: [],
      });
    } finally {
      setMcpTesting(false);
    }
  };

  const handleImportMcpForm = async () => {
    const payload = buildMcpPayload();
    if (!payload || mcpSubmitting) return;
    setMcpSubmitting(true);
    try {
      await runAction((b) => (b as unknown as ExtendedMcpBridge).importMcpServer(payload));
      setMcpServerId('');
      setMcpUrl('');
      setMcpAuthToken('');
      setMcpHeadersText('');
      setMcpCommandLine('');
      setMcpEnvText('');
      setMcpJsonSpec('');
      setMcpTestResult(null);
      pushToast({
        id: `mcp-sync-${Date.now()}`,
        text: isRu
          ? 'MCP-сервер подключён и синхронизирован с Hermes'
          : 'MCP server connected and synced to Hermes',
        tone: 'success',
      });
    } catch (err) {
      handleActionError(err);
    } finally {
      setMcpSubmitting(false);
    }
  };

  const handleTestSavedServer = async (srv: ExtendedHostMcpServer) => {
    if (testingSavedServerId) return;
    setTestingSavedServerId(srv.id);
    try {
      const mcpBridge = bridge as unknown as ExtendedMcpBridge;
      if (!mcpBridge.testMcpServer) {
        pushToast({
          id: `mcp-test-unavail-${Date.now()}`,
          text: isRu
            ? 'Проверка подключения недоступна в текущем режиме'
            : 'Connection test is unavailable in the current bridge mode',
          tone: 'warning',
        });
        return;
      }
      const savedPayload: McpServerFormInput = {
        id: srv.id,
        transport: srv.transport,
        ...(srv.url ? { url: srv.url } : {}),
        ...(srv.command ? { command: srv.command } : {}),
      };
      const res = await mcpBridge.testMcpServer(savedPayload);
      setSavedServerTestResults((prev) => ({ ...prev, [srv.id]: res }));
      pushToast({
        id: `mcp-test-${srv.id}-${Date.now()}`,
        text: res.ok
          ? `${srv.name}: ${res.statusMessage} (${res.toolsCount} tools)`
          : `${srv.name}: ${res.statusMessage}`,
        tone: res.ok ? 'success' : 'error',
      });
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setSavedServerTestResults((prev) => ({
        ...prev,
        [srv.id]: {
          ok: false,
          transport: srv.transport,
          statusMessage: msg,
          toolsCount: 0,
          toolNames: [],
        },
      }));
      handleActionError(err);
    } finally {
      setTestingSavedServerId(null);
    }
  };

  return (
    <div
      className="sen-screen-root"
      data-layer="Screen_PluginsCatalog"
      data-state={activeState}
      data-testid="screen-plugins"
      dir={dir}
      lang={snapshot.locale}
    >
      {showDebugBar ? (
        <div className="sen-screen-statebar">
          <span className="sen-screen-statebar-title">
            <PluginPuzzleIcon size={15} />
            <span>{tr.t('nav.screen.plugins')}</span>
            <Badge mono>{activeState}</Badge>
          </span>
          <SegmentedControl
            ariaLabel={tr.t('nav.screen.plugins')}
            value={activeState}
            data-testid="plugins-state-switcher"
            onChange={(next) => {
              void runAction((b) => b.setScreenState('screen-plugins', next)).catch(
                handleActionError,
              );
            }}
            options={SCREEN_STATE_INVENTORY['screen-plugins'].map((s) => ({
              value: s,
              label: resolvePluginsStateLabel(s, tr),
            }))}
          />
        </div>
      ) : null}

      {/* Primary Catalog Tabs + Filter */}
      <div style={{ display: 'flex', flexWrap: 'wrap', alignItems: 'center', justifyContent: 'space-between', gap: 10 }}>
        <Tabs<VisiblePluginsTab>
          ariaLabel="Plugin catalog tabs"
          value={activeTab}
          onChange={handleTabChange}
          items={[
            { id: 'vm-add-ons', label: tr.t('plugins.tab.addons'), badge: plugins.vmAddons.length },
            { id: 'apps', label: tr.t('plugins.tab.apps'), badge: plugins.hostMcpServers.length },
          ]}
        />
        <div style={{ width: 210 }}>
          <TextInput
            type="search"
            ariaLabel={tr.t('plugins.filterPlaceholder')}
            placeholder={tr.t('plugins.filterPlaceholder')}
            value={catalogFilter}
            onChange={setCatalogFilter}
          />
        </div>
      </div>

      {/* STATE: host-mcp */}
      {activeState === 'host-mcp' && (
        <div className="sen-screen-stack">
          <Card data-layer="CustomMcpImportCard" data-testid="plugins-mcp-import-card">
            <SectionHeader
              icon={<LinkIcon size={16} />}
              title={tr.t('plugins.mcp.importTitle')}
              subtitle={tr.t('plugins.mcp.importDesc')}
              actions={
                <Badge mono>
                  <bdi dir="ltr">{plugins.hostMcpServers.length}</bdi>
                </Badge>
              }
            />
            <div
              style={{
                width: '100%',
                boxSizing: 'border-box',
                display: 'flex',
                flexDirection: 'column',
                gap: 10,
              }}
            >
              <div style={{ display: 'flex', flexWrap: 'wrap', alignItems: 'center', gap: 8 }}>
                <SegmentedControl<McpFormMode>
                  ariaLabel="MCP transport mode"
                  data-testid="plugins-mcp-mode-switcher"
                  value={mcpMode}
                  onChange={(next) => {
                    setMcpMode(next);
                    setMcpTestResult(null);
                  }}
                  options={[
                    { value: 'http', label: isRu ? 'URL (HTTP/SSE)' : 'Remote URL (HTTP)' },
                    { value: 'stdio', label: isRu ? 'Команда (stdio)' : 'Command (stdio)' },
                    { value: 'json', label: 'JSON' },
                  ]}
                />
              </div>

              {mcpMode === 'http' && (
                <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
                  <div
                    style={{
                      display: 'grid',
                      gridTemplateColumns: 'repeat(auto-fit, minmax(210px, 1fr))',
                      gap: 8,
                    }}
                  >
                    <label style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
                      <span style={{ fontSize: 11.5, fontWeight: 600, color: 'var(--text-secondary)' }}>
                        {isRu ? 'Имя / ID сервера (необязательно)' : 'Server Name / ID (optional)'}
                      </span>
                      <TextInput
                        ariaLabel="MCP server ID"
                        placeholder="linear or github-mcp"
                        value={mcpServerId}
                        data-testid="mcp-server-id-input"
                        onChange={setMcpServerId}
                      />
                    </label>
                    <label style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
                      <span style={{ fontSize: 11.5, fontWeight: 600, color: 'var(--text-secondary)' }}>
                        {isRu ? 'URL эндпоинта' : 'Endpoint URL'}
                      </span>
                      <TextInput
                        mono
                        dir="ltr"
                        ariaLabel="MCP endpoint URL"
                        placeholder="https://mcp.example.com/mcp"
                        value={mcpUrl}
                        data-testid="mcp-server-url-input"
                        onChange={setMcpUrl}
                      />
                    </label>
                  </div>

                  <label style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
                    <span style={{ fontSize: 11.5, fontWeight: 600, color: 'var(--text-secondary)' }}>
                      {isRu ? 'Auth / Bearer-токен' : 'Auth / Bearer Token'}
                    </span>
                    <TextInput
                      type="password"
                      mono
                      dir="ltr"
                      ariaLabel="MCP auth token"
                      placeholder="Bearer token / API key (optional, stored in Secret Vault)"
                      value={mcpAuthToken}
                      data-testid="mcp-server-token-input"
                      onChange={setMcpAuthToken}
                    />
                  </label>

                  <label style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
                    <span style={{ fontSize: 11.5, fontWeight: 600, color: 'var(--text-secondary)' }}>
                      {isRu ? 'Дополнительные заголовки (необязательно)' : 'Optional Custom Headers'}
                    </span>
                    <textarea
                      rows={2}
                      dir="ltr"
                      aria-label="MCP custom headers"
                      className="sen-input sen-input--mono"
                      placeholder="X-API-Key: your-key (one Header: Value per line)"
                      value={mcpHeadersText}
                      data-testid="mcp-server-headers-input"
                      style={{ boxSizing: 'border-box', resize: 'vertical' }}
                      onChange={(e) => {
                        setMcpHeadersText(e.target.value);
                      }}
                    />
                  </label>
                </div>
              )}

              {mcpMode === 'stdio' && (
                <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
                  <div
                    style={{
                      display: 'grid',
                      gridTemplateColumns: 'repeat(auto-fit, minmax(210px, 1fr))',
                      gap: 8,
                    }}
                  >
                    <label style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
                      <span style={{ fontSize: 11.5, fontWeight: 600, color: 'var(--text-secondary)' }}>
                        {isRu ? 'Имя / ID сервера (необязательно)' : 'Server Name / ID (optional)'}
                      </span>
                      <TextInput
                        ariaLabel="MCP server ID"
                        placeholder="github"
                        value={mcpServerId}
                        data-testid="mcp-server-id-input"
                        onChange={setMcpServerId}
                      />
                    </label>
                    <label style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
                      <span style={{ fontSize: 11.5, fontWeight: 600, color: 'var(--text-secondary)' }}>
                        {isRu ? 'Команда и аргументы' : 'Command & Arguments'}
                      </span>
                      <TextInput
                        mono
                        dir="ltr"
                        ariaLabel="MCP command and arguments"
                        placeholder="npx -y @modelcontextprotocol/server-github"
                        value={mcpCommandLine}
                        data-testid="mcp-server-cmd-input"
                        onChange={setMcpCommandLine}
                      />
                    </label>
                  </div>

                  <label style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
                    <span style={{ fontSize: 11.5, fontWeight: 600, color: 'var(--text-secondary)' }}>
                      {isRu ? 'Переменные окружения / API-токены' : 'Environment Variables / API Tokens'}
                    </span>
                    <textarea
                      rows={3}
                      dir="ltr"
                      aria-label="MCP environment variables"
                      className="sen-input sen-input--mono"
                      placeholder="GITHUB_PERSONAL_ACCESS_TOKEN=ghp_... (one KEY=VALUE per line, stored in Secret Vault)"
                      value={mcpEnvText}
                      data-testid="mcp-server-env-input"
                      style={{ boxSizing: 'border-box', resize: 'vertical' }}
                      onChange={(e) => {
                        setMcpEnvText(e.target.value);
                      }}
                    />
                  </label>
                </div>
              )}

              {mcpMode === 'json' && (
                <label style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
                  <span style={{ fontSize: 11.5, fontWeight: 600, color: 'var(--text-secondary)' }}>
                    {isRu ? 'Конфигурация MCP (JSON)' : 'MCP Server JSON Config'}
                  </span>
                  <textarea
                    rows={4}
                    dir="ltr"
                    aria-label="Custom MCP server JSON spec"
                    className="sen-input sen-input--mono"
                    placeholder='{ "mcpServers": { "name": { "url": "https://mcp.example.com/mcp", "headers": { "Authorization": "Bearer ..." } } } }'
                    value={mcpJsonSpec}
                    data-testid="mcp-server-json-input"
                    style={{ boxSizing: 'border-box', resize: 'vertical' }}
                    onChange={(e) => {
                      setMcpJsonSpec(e.target.value);
                    }}
                  />
                </label>
              )}

              {mcpTestResult ? (
                <div
                  data-testid="plugins-mcp-test-result"
                  role="status"
                  style={{
                    display: 'flex',
                    alignItems: 'flex-start',
                    gap: 8,
                    padding: '8px 10px',
                    borderRadius: 8,
                    fontSize: 12,
                    backgroundColor: 'var(--surface-well, #efefef)',
                    border: mcpTestResult.ok
                      ? '1px solid var(--status-healthy, #16a34a)'
                      : '1px solid var(--status-destructive, #dc2626)',
                    color: 'var(--text-primary)',
                  }}
                >
                  <span
                    style={{
                      display: 'inline-flex',
                      marginTop: 1,
                      color: mcpTestResult.ok
                        ? 'var(--status-healthy, #16a34a)'
                        : 'var(--status-destructive, #dc2626)',
                    }}
                  >
                    {mcpTestResult.ok ? <CheckCircleIcon size={15} /> : <WarningTriangleIcon size={15} />}
                  </span>
                  <div style={{ display: 'flex', flexDirection: 'column', gap: 2, minWidth: 0 }}>
                    <span style={{ fontWeight: 600 }}>
                      {mcpTestResult.statusMessage}
                      {mcpTestResult.ok ? ` · ${mcpTestResult.toolsCount} tools` : ''}
                    </span>
                    {mcpTestResult.ok && mcpTestResult.toolNames.length > 0 ? (
                      <span
                        dir="ltr"
                        style={{
                          fontSize: 11.5,
                          color: 'var(--text-secondary)',
                          fontFamily: 'var(--font-mono, monospace)',
                          wordBreak: 'break-word',
                        }}
                      >
                        {mcpTestResult.toolNames.slice(0, 6).join(', ')}
                      </span>
                    ) : null}
                  </div>
                </div>
              ) : null}

              <div
                style={{
                  display: 'flex',
                  flexWrap: 'wrap',
                  alignItems: 'center',
                  justifyContent: 'flex-end',
                  gap: 8,
                }}
              >
                <Button
                  size="sm"
                  variant="secondary"
                  icon={<ActivityIcon size={14} />}
                  disabled={!canSubmitMcpForm || mcpTesting || mcpSubmitting}
                  data-testid="plugins-mcp-test-btn"
                  onClick={() => {
                    void handleTestMcpForm();
                  }}
                >
                  {mcpTesting
                    ? isRu
                      ? 'Проверка...'
                      : 'Testing...'
                    : isRu
                      ? 'Проверить подключение'
                      : 'Test Connection'}
                </Button>
                <Button
                  size="sm"
                  variant="primary"
                  icon={<PlusIcon size={14} />}
                  disabled={!canSubmitMcpForm || mcpSubmitting}
                  data-testid="plugins-mcp-import-btn"
                  onClick={() => {
                    void handleImportMcpForm();
                  }}
                >
                  {mcpSubmitting
                    ? isRu
                      ? 'Подключение...'
                      : 'Connecting...'
                    : isRu
                      ? 'Подключить и синхронизировать'
                      : 'Connect & Sync'}
                </Button>
              </div>
            </div>
          </Card>

          <Card data-layer="HostMcpPresetsCard" data-testid="plugins-mcp-presets-card">
            <SectionHeader
              icon={<WrenchIcon size={16} />}
              title={tr.t('plugins.mcp.presetsTitle')}
            />
            {filteredMcpServers.length === 0 ? (
              <div className="sen-empty-well">{tr.t('common.noResults')}</div>
            ) : (
              filteredMcpServers.map((rawSrv) => {
                const srv = rawSrv as ExtendedHostMcpServer;
                const transportBadge = srv.transport === 'streamable-http' ? 'HTTP' : 'stdio';
                const endpointSummary = srv.url ?? srv.command ?? null;
                const savedTest = savedServerTestResults[srv.id];
                const descriptionParts = [
                  transportBadge,
                  ...(endpointSummary ? [endpointSummary] : []),
                  `${srv.advertisedToolsCount} tools`,
                ];
                if (savedTest) {
                  descriptionParts.push(
                    savedTest.ok
                      ? `✓ ${savedTest.statusMessage}`
                      : `✗ ${savedTest.statusMessage}`,
                  );
                }

                return (
                  <SettingRow
                    key={srv.id}
                    icon={getMcpServerIcon(srv.id, srv.name)}
                    title={
                      <span
                        style={{
                          display: 'inline-flex',
                          flexWrap: 'wrap',
                          alignItems: 'center',
                          gap: 6,
                        }}
                      >
                        <span>{srv.name}</span>
                        <Badge mono>{transportBadge}</Badge>
                        {srv.hasAuthToken ? (
                          <Badge tone="neutral">
                            <KeyVaultIcon size={11} />
                            <span>{isRu ? 'Токен' : 'Auth token'}</span>
                          </Badge>
                        ) : null}
                        {srv.envKeys && srv.envKeys.length > 0 ? (
                          <Badge mono>{`${srv.envKeys.length} env`}</Badge>
                        ) : null}
                      </span>
                    }
                    description={descriptionParts.join(' · ')}
                    actions={
                      <div style={{ display: 'inline-flex', flexWrap: 'wrap', alignItems: 'center', gap: 6 }}>
                        {srv.optionalAdapter && !srv.availableOnPlatform ? (
                          <Badge mono>{tr.t('common.optional').toUpperCase()}</Badge>
                        ) : (
                          <>
                            <Button
                              size="sm"
                              variant="secondary"
                              icon={<ActivityIcon size={14} />}
                              disabled={testingSavedServerId === srv.id}
                              data-testid={`mcp-test-${srv.id}`}
                              onClick={() => {
                                void handleTestSavedServer(srv);
                              }}
                            >
                              {testingSavedServerId === srv.id
                                ? '...'
                                : isRu
                                  ? 'Тест'
                                  : 'Test'}
                            </Button>
                            <Button
                              size="sm"
                              icon={<LinkIcon size={14} />}
                              variant={srv.connected ? 'secondary' : 'primary'}
                              onClick={() => {
                                void runAction((b) =>
                                  srv.connected && b.disconnectHostMcpPreset
                                    ? b.disconnectHostMcpPreset(srv.id)
                                    : b.connectHostMcpPreset(srv.id),
                                )
                                  .then(() => {
                                    pushToast({
                                      id: `mcp-toggle-${srv.id}-${Date.now()}`,
                                      text: tr.t('toast.settingApplied'),
                                      tone: 'success',
                                    });
                                  })
                                  .catch(handleActionError);
                              }}
                            >
                              {srv.connected ? tr.t('common.disconnect') : tr.t('common.connect')}
                            </Button>
                            <Button
                              size="sm"
                              icon={<TrashIcon size={14} />}
                              onClick={() => {
                                void runAction((b) => b.removeMcpServer(srv.id))
                                  .then(() => {
                                    pushToast({
                                      id: `mcp-remove-${srv.id}-${Date.now()}`,
                                      text: tr.t('toast.pluginRemoved'),
                                      tone: 'success',
                                    });
                                  })
                                  .catch(handleActionError);
                              }}
                            >
                              {tr.t('common.remove')}
                            </Button>
                          </>
                        )}
                      </div>
                    }
                  />
                );
              })
            )}
          </Card>

          {hostAppsServer ? (
            <Card data-layer="ConnectedAppExpandableCard">
              <SectionHeader
                icon={<SlidersIcon size={16} />}
                title={`${tr.t('plugins.mcp.connectedAppTitle')}: ${hostAppsServer.name}`}
              />
              {hostAppsServer.rules.map((rule) => (
                <SettingRow
                  key={rule.id}
                  icon={<SlidersIcon size={15} />}
                  title={rule.label}
                  actions={
                    <SegmentedControl<PolicyRuleDecision>
                      ariaLabel={`Rule for ${rule.label}`}
                      value={rule.decision}
                      onChange={(decision) => {
                        void runAction((b) =>
                          b.updateMcpToolRule(hostAppsServer.id, rule.id, decision),
                        )
                          .then(() => {
                            pushToast({
                              id: `mcp-rule-${rule.id}-${Date.now()}`,
                              text: tr.t('toast.settingsSaved'),
                              tone: 'success',
                            });
                          })
                          .catch(handleActionError);
                      }}
                      options={[
                        { value: 'allow', label: tr.t('common.allow') },
                        { value: 'confirm', label: tr.t('common.confirmRule') },
                        { value: 'deny', label: tr.t('common.deny') },
                      ]}
                    />
                  }
                />
              ))}
            </Card>
          ) : null}
        </div>
      )}

      {/* STATE: install-progress + legacy VM Add-ons states (VM Add-ons + Live Progress when active) */}
      {(activeState === 'install-progress' ||
        activeState === 'recommendations' ||
        activeState === 'ai-addons' ||
        activeState === 'vm-integrations') && (
        <div className="sen-screen-stack">
          {!activeInstall && failedAddons.length === 1 && failedAddons[0] ? (
            <DownloadErrorBanner
              component={resolveComponentKindFromAddonId(failedAddons[0].id)}
              componentName={failedAddons[0].name}
              rawError={failedAddons[0].backoffNote}
              attemptCount={failedAddons[0].failureAttempts}
              locale={snapshot.locale}
              testId="plugins-download-error-summary"
              retryTestId={`plugins-summary-retry-${failedAddons[0].id}`}
              onRetry={() => {
                const targetId = failedAddons[0]?.id;
                if (!targetId) return;
                void runAction((b) => b.retryFailedPlugin(targetId)).catch(handleActionError);
              }}
            />
          ) : !activeInstall && failedAddons.length > 1 ? (
            <Card variant="alert" data-testid="plugins-download-error-summary">
              <SectionHeader
                icon={<WarningTriangleIcon size={16} />}
                title={
                  isRu
                    ? `Не удалось скачать компоненты (${failedAddons.length})`
                    : `Could not download ${failedAddons.length} components`
                }
                subtitle={
                  isRu
                    ? `Компоненты не установлены и их функции сейчас недоступны: ${failedAddons.map((a) => a.name).join(', ')}. Проверьте причину ниже и повторите скачивание.`
                    : `These components are not installed and their features are currently unavailable: ${failedAddons.map((a) => a.name).join(', ')}.`
                }
                actions={
                  <Button
                    size="sm"
                    variant="primary"
                    icon={<RefreshIcon size={14} />}
                    data-testid="plugins-summary-retry-first"
                    onClick={() => {
                      const first = failedAddons[0];
                      if (!first) return;
                      void runAction((b) => b.retryFailedPlugin(first.id)).catch(
                        handleActionError,
                      );
                    }}
                  >
                    {isRu ? 'Повторить скачивание' : 'Retry download'}
                  </Button>
                }
              />
            </Card>
          ) : null}

          {activeInstall ? (() => {
            const displayLogLines = activeInstall.logLines
              .filter((line) => line.trim().length > 0)
              .map((line) => formatInstallLogLine(line, tr));
            const logToggleLabel = installLogExpanded
              ? tr.t('plugins.install.hideLog')
              : displayLogLines.length > 0
                ? tr.t('plugins.install.showLogCount', { count: displayLogLines.length })
                : tr.t('plugins.install.toggleLog');

            return (
              <Card data-layer="VmAddonInstallProgress" data-testid="plugins-14stage-install-card">
                <SectionHeader
                  icon={<PackageIcon size={16} />}
                  title={tr.t('plugins.install.title', { plugin: activeInstall.addonName })}
                  subtitle={tr.t('plugins.install.stageProgress', {
                    stageNum: activeInstall.stageIndex,
                    stage: resolveStageLabel(activeInstall.stageName, tr),
                  })}
                  actions={
                    <div style={{ display: 'inline-flex', gap: 6 }}>
                      <Button
                        size="sm"
                        aria-expanded={installLogExpanded}
                        data-testid="plugins-install-log-toggle"
                        onClick={() => {
                          setInstallLogExpanded((v) => !v);
                        }}
                      >
                        {logToggleLabel}
                      </Button>
                      <Button
                        size="sm"
                        icon={<StopSquareIcon size={14} />}
                        onClick={() => {
                          void runAction((b) => b.cancelPluginInstall()).catch(handleActionError);
                        }}
                      >
                        {tr.t('common.cancel')}
                      </Button>
                    </div>
                  }
                />
                <Meter
                  value={activeInstall.progressPercent}
                  max={100}
                  detail={`${activeInstall.progressPercent}% · ${activeInstall.elapsedSeconds}s`}
                />
                <div className="sen-stage-chips" data-testid="plugins-14-stages">
                  {ADDON_14_STAGES.map((stage, idx) => {
                    const stageNum = idx + 1;
                    const isDone = stageNum < activeInstall.stageIndex;
                    const isCurrent = stageNum === activeInstall.stageIndex;
                    return (
                      <span
                        key={stage}
                        className={[
                          'sen-stage-chip',
                          isDone ? 'is-done' : '',
                          isCurrent ? 'is-current' : '',
                        ]
                          .filter(Boolean)
                          .join(' ')}
                      >
                        {stageNum}. {resolveStageLabel(stage, tr)}
                      </span>
                    );
                  })}
                </div>
                {installLogExpanded && (
                  <div
                    className="sen-log-box"
                    data-testid="plugins-install-log"
                    style={{ maxHeight: 240, overflowY: 'auto' }}
                  >
                    {displayLogLines.length > 0 ? (
                      displayLogLines.map((line, idx) => (
                        <div key={`${idx}-${line.slice(0, 24)}`}>
                          <bdi dir="auto">{line}</bdi>
                        </div>
                      ))
                    ) : (
                      <span data-testid="plugins-install-log-empty">
                        {tr.t('plugins.install.logWaitingPlaceholder')}
                      </span>
                    )}
                  </div>
                )}
              </Card>
            );
          })() : null}

          <Card data-testid="plugins-10-addons-list">
            <SectionHeader
              icon={<PackageIcon size={16} />}
              title={tr.t('plugins.addons.title')}
            />
            {allAddons.length === 0 ? (
              <div className="sen-empty-well">{tr.t('common.noResults')}</div>
            ) : (
              allAddons.map((addon) => {
                const isDownloading = activeInstall?.addonId === addon.id;
                const isStrictlyInstalled = isComponentStrictlyInstalled(addon, addon.installed);
                const hasFailed =
                  !isStrictlyInstalled &&
                  !isDownloading &&
                  Boolean(addon.backoffNote || addon.failureAttempts > 0);
                return (
                  <div
                    key={addon.id}
                    className="sen-addon-row-wrap"
                    data-testid={`addon-row-${addon.id}`}
                  >
                    <SettingRow
                      icon={getAddonIcon(addon.id, addon.name)}
                      title={addon.name}
                      description={getAddonDescription(addon.id, addon.name, tr)}
                      actions={
                        <div style={{ display: 'inline-flex', alignItems: 'center', gap: 8 }}>
                          {!isStrictlyInstalled && addon.sizeLabel ? (
                            <Badge mono>
                              <HardDriveIcon size={11} />
                              <span>{formatSizeBadge(addon.sizeLabel)}</span>
                            </Badge>
                          ) : null}
                          {isDownloading && activeInstall ? (
                            <Badge tone="primary" mono data-testid={`addon-downloading-${addon.id}`}>
                              {isRu
                                ? `Скачивание ${Math.round(activeInstall.progressPercent)}%`
                                : `Downloading ${Math.round(activeInstall.progressPercent)}%`}
                            </Badge>
                          ) : isStrictlyInstalled ? (
                            <>
                              <Badge
                                tone="healthy"
                                dot
                                data-testid={`addon-downloaded-badge-${addon.id}`}
                              >
                                {tr.t('plugins.downloadedBadge')}
                              </Badge>
                              {isCoreVmAddon(addon) ? (
                                <Badge tone="neutral" data-testid={`addon-core-badge-${addon.id}`}>
                                  <ShieldCheckIcon size={11} />
                                  <span>{isRu ? 'Базовый' : 'Core'}</span>
                                </Badge>
                              ) : (
                                <Button
                                  size="sm"
                                  icon={<TrashIcon size={14} />}
                                  variant="secondary"
                                  onClick={() => {
                                    void runAction((b) => b.removePlugin(addon.id))
                                      .then(() => {
                                        pushToast({
                                          id: `addon-remove-${addon.id}-${Date.now()}`,
                                          text: tr.t('toast.pluginRemoved'),
                                          tone: 'success',
                                        });
                                      })
                                      .catch(handleActionError);
                                  }}
                                >
                                  {tr.t('common.remove')}
                                </Button>
                              )}
                            </>
                          ) : hasFailed ? (
                            <Badge tone="destructive" data-testid={`addon-failed-badge-${addon.id}`}>
                              {isRu ? 'Не скачалось' : 'Download failed'}
                            </Badge>
                          ) : (
                            <Button
                              size="sm"
                              icon={<UpdatesDownloadIcon size={14} />}
                              variant="primary"
                              onClick={() => {
                                void runAction((b) => b.installPlugin(addon.id))
                                  .then(() => {
                                    pushToast({
                                      id: `addon-install-${addon.id}-${Date.now()}`,
                                      text: tr.t('toast.pluginInstallStarted'),
                                      tone: 'success',
                                    });
                                  })
                                  .catch(handleActionError);
                              }}
                            >
                              {tr.t('common.install')}
                            </Button>
                          )}
                        </div>
                      }
                    />
                    {hasFailed ? (
                      <DownloadErrorBanner
                        compact
                        component={resolveComponentKindFromAddonId(addon.id)}
                        componentName={addon.name}
                        rawError={addon.backoffNote}
                        attemptCount={addon.failureAttempts}
                        locale={snapshot.locale}
                        testId={`addon-error-banner-${addon.id}`}
                        retryTestId={`addon-retry-btn-${addon.id}`}
                        onRetry={() => {
                          void runAction((b) => b.retryFailedPlugin(addon.id))
                            .then(() => {
                              pushToast({
                                id: `addon-retry-${addon.id}-${Date.now()}`,
                                text: tr.t('toast.pluginInstallStarted'),
                                tone: 'success',
                              });
                            })
                            .catch(handleActionError);
                        }}
                      />
                    ) : null}
                  </div>
                );
              })
            )}
          </Card>
        </div>
      )}

      {/* STATE: failure-backoff */}
      {activeState === 'failure-backoff' && (
        <div className="sen-screen-stack">
          {plugins.vmAddons.some((a) => a.outdatedBaseImage) ? (
            <Card variant="alert" data-testid="plugins-outdated-vm-banner">
              <SectionHeader
                icon={<WarningTriangleIcon size={16} />}
                title={tr.t('plugins.backoff.outdatedVmTitle')}
                actions={
                  <Button
                    size="sm"
                    variant="primary"
                    icon={<RefreshIcon size={14} />}
                    onClick={() => {
                      void runAction((b) => b.startProvisioning()).catch(handleActionError);
                    }}
                  >
                    {tr.t('plugins.backoff.rebuildVm')}
                  </Button>
                }
              />
            </Card>
          ) : null}

          <Card data-testid="plugins-backoff-card">
            <SectionHeader
              icon={<HistoryIcon size={16} />}
              title={tr.t('plugins.backoff.scheduleTitle')}
            />
            {plugins.vmAddons.filter((a) => a.failureAttempts > 0).length === 0 ? (
              <div className="sen-empty-well">{tr.t('common.noResults')}</div>
            ) : (
              plugins.vmAddons
                .filter((a) => !a.installed && (a.failureAttempts > 0 || Boolean(a.backoffNote)))
                .map((addon) => (
                  <DownloadErrorBanner
                    key={addon.id}
                    compact
                    component={resolveComponentKindFromAddonId(addon.id)}
                    componentName={addon.name}
                    rawError={addon.backoffNote}
                    attemptCount={addon.failureAttempts}
                    locale={snapshot.locale}
                    testId={`plugins-backoff-error-${addon.id}`}
                    retryTestId={`plugins-backoff-retry-${addon.id}`}
                    onRetry={() => {
                      void runAction((b) => b.retryFailedPlugin(addon.id)).catch(
                        handleActionError,
                      );
                    }}
                  />
                ))
            )}
          </Card>
        </div>
      )}
    </div>
  );
}
