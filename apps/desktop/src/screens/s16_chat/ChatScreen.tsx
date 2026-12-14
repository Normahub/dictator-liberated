import {
  memo,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ChangeEvent,
  type ClipboardEvent,
  type DragEvent,
  type KeyboardEvent,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
} from 'react';
import { createTranslator, getDirection, type SupportedLocale } from '@dictator-liberated/i18n';
import { isWindowBackgrounded } from '../../utils/windowVisibility';
import { useMotion } from '../../theme';
import { isComponentStrictlyInstalled } from '../../utils/downloadErrors';
import {
  isTauriRuntime,
  useBridge,
  type AppSnapshot,
  type HermesChatAttachmentInput,
  type HermesChatAttachmentSummary,
  type HermesChatStreamEvent,
  type HermesContextUsage,
  type HermesConversationChannel,
  type HermesQueuedMessage,
  type HermesToolInvocation,
  type HermesToolInvocationStatus,
  type HermesToolSource,
  type ModelDescriptor,
  type PendingSecretRequest,
  type ProviderAccount,
  type ProviderKind,
  type ReasoningEffort,
  type RuntimeConfirmRequest,
  type SlashCommandDescriptor,
  type VmPhase,
  type VmSharedFolder,
} from '../../bridge';
import {
  Badge,
  Button,
  CalendarIcon,
  CheckIcon,
  ChevronDownIcon,
  ChevronLeftIcon,
  ChevronRightIcon,
  CloseXIcon,
  CodeIcon,
  ComputerVmIcon,
  CopyIcon,
  DocumentIcon,
  EditIcon,
  ExternalLinkIcon,
  EyeIcon,
  EyeOffIcon,
  FlowBranchIcon,
  FolderIcon,
  GlobeIcon,
  KeyboardIcon,
  LinkIcon,
  MemoryBrainIcon,
  MicIcon,
  PackageIcon,
  PlayIcon,
  PluginPuzzleIcon,
  PlusIcon,
  ProviderIcon,
  RefreshIcon,
  SearchIcon,
  ShieldCheckIcon,
  DictatorLiberatedCrestIcon,
  SendIcon,
  SparkleCpuIcon,
  SparkleIcon,
  StopIcon,
  TelegramPaperPlaneIcon,
  TerminalIcon,
  TrashIcon,
  WarningTriangleIcon,
  WaveformIcon,
  WrenchIcon,
  type ProviderIconId,
} from '../../components/ui';
import {
  LiveWaveformVisualizer,
  type MicLevelSample,
} from '../../components/ui/LiveWaveformVisualizer';
import { AiParticleOrb, type ParticleOrbMode } from '../s02_home/AiParticleOrb';
import { VmVncViewport } from '../../components/vnc/VmVncViewport';
import type { RfbConnectionState as VncConnectionStatus } from '../../components/vnc/rfbClient';
import './chat.css';

/* ============================================================================
 * Types, Constants & Authoritative Normalizers
 * ============================================================================ */

export interface ChatScreenProps {
  readonly debugStates?: boolean;
  readonly pendingConfirmation?: RuntimeConfirmRequest | null;
  readonly onApproveConfirmation?: (remember: boolean) => void;
  readonly onDeclineConfirmation?: () => void;
  readonly pendingOpenConversationId?: string | null;
  readonly onConsumePendingConversation?: () => void;
}

type ChannelFilter = 'all' | HermesConversationChannel;

const MAX_ATTACH_IMAGES = 4;
const MAX_ATTACH_FILES = 6;
const MAX_IMAGE_BYTES = 20 * 1024 * 1024;
const MAX_FILE_BYTES = 40 * 1024 * 1024;

const DICTATOR_LIBERATED_MCP_EXACT_TOOLS: ReadonlySet<string> = new Set([
  'web_search',
  'web_fetch',
  'webfetch',
  'widget_create',
  'widget_update',
  'widget_send_file',
  'widget_expand_history',
]);

const BUILTIN_SLASH_DESC_COMMANDS: ReadonlySet<string> = new Set([
  'new',
  'clear',
  'title',
  'status',
  'commands',
  'help',
  'models',
  'model',
  'effort',
  'compact',
  'skills',
  'web',
  'plugins',
  'memory',
  'log',
  'permissions',
  'plan',
  'goal',
  'loop',
  'ask',
  'remember',
  'recall',
  'tasks',
  'agents',
]);

const SLASH_DESC_FALLBACKS: Readonly<
  Record<string, { readonly en: string; readonly ru: string }>
> = {
  tasks: {
    en: 'List recent background tasks',
    ru: 'Показать недавние фоновые задачи',
  },
};

function normalizeSlashUsageHint(command: string, rawHint?: string | null): string | null {
  if (!rawHint) return null;
  let cleaned = rawHint.trim();
  if (!cleaned) return null;
  const cleanCmd = command.trim().replace(/^\/+/, '').toLowerCase();
  if (cleanCmd) {
    const lower = cleaned.toLowerCase();
    if (lower === `/${cleanCmd}` || lower === cleanCmd) {
      return null;
    }
    if (lower.startsWith(`/${cleanCmd} `)) {
      cleaned = cleaned.slice(cleanCmd.length + 2).trim();
    } else if (lower.startsWith(`${cleanCmd} `)) {
      cleaned = cleaned.slice(cleanCmd.length + 1).trim();
    }
  }
  return cleaned.length > 0 ? cleaned : null;
}

function localizeSlashCommand(
  cmd: SlashCommandDescriptor,
  locale: SupportedLocale,
  tr: { readonly t: (key: never, params?: Record<string, string | number>) => string },
): SlashCommandDescriptor {
  const cleanCmd = cmd.command.trim().replace(/^\/+/, '');
  const lower = cleanCmd.toLowerCase();
  const usageHint = normalizeSlashUsageHint(cleanCmd, cmd.usageHint);
  const shouldUseLocaleCatalog =
    BUILTIN_SLASH_DESC_COMMANDS.has(lower) && (locale !== 'en' || !cmd.description.trim());
  const localeFallback =
    SLASH_DESC_FALLBACKS[lower]?.[locale === 'ru' ? 'ru' : 'en'] ?? cmd.description;
  const description = shouldUseLocaleCatalog
    ? tFallback(tr, `chat.slash.desc.${lower}`, localeFallback)
    : cmd.description.trim() || localeFallback;
  return {
    ...cmd,
    command: cleanCmd,
    usageHint,
    description,
  };
}

const FALLBACK_SLASH_COMMANDS: readonly SlashCommandDescriptor[] = [
  {
    command: 'help',
    description: 'Show all available commands',
    category: 'harness',
    fromPlugin: false,
    localOnly: true,
  },
  {
    command: 'status',
    description: 'Show VM, model & tools status',
    category: 'harness',
    fromPlugin: false,
    localOnly: true,
  },
  {
    command: 'new',
    description: 'Start a new conversation',
    category: 'harness',
    fromPlugin: false,
    localOnly: true,
  },
  {
    command: 'clear',
    description: 'Clear messages in current chat',
    category: 'harness',
    fromPlugin: false,
    localOnly: true,
  },
  {
    command: 'title',
    usageHint: '<title>',
    description: 'Set or refresh AI chat title',
    category: 'harness',
    fromPlugin: false,
    localOnly: true,
  },
  {
    command: 'models',
    description: 'List connected models and providers',
    category: 'harness',
    fromPlugin: false,
    localOnly: true,
  },
  {
    command: 'model',
    usageHint: '<model-id>',
    description: 'Switch primary AI model',
    category: 'hermes',
    fromPlugin: false,
    localOnly: true,
  },
  {
    command: 'effort',
    usageHint: '<low|medium|high|max>',
    description: 'Adjust reasoning effort level',
    category: 'hermes',
    fromPlugin: false,
    localOnly: true,
  },
  {
    command: 'compact',
    description: 'Compact conversation context history',
    category: 'hermes',
    fromPlugin: false,
    localOnly: false,
  },
  {
    command: 'skills',
    description: 'List active skills and MCP tools',
    category: 'hermes',
    fromPlugin: false,
    localOnly: true,
  },
  {
    command: 'web',
    usageHint: '<url or query>',
    description: 'Search or fetch web pages via Dictator MCP',
    category: 'harness',
    fromPlugin: false,
    localOnly: false,
  },
];

interface ChatBridgeExt {
  readonly onChatConversationsUpdated?: (listener: (payload?: unknown) => void) => () => void;
}

interface NormalizedSummary {
  readonly id: string;
  readonly title: string;
  readonly channel: HermesConversationChannel;
  readonly updatedAtMs: number;
  readonly createdAtMs: number;
  readonly messageCount: number;
  readonly lastMessagePreview: string;
  readonly model?: string | null;
  readonly providerId?: string | null;
  readonly titleAutoGenerated?: boolean;
  readonly contextUsage?: HermesContextUsage | null;
  readonly workingDir?: string | null;
  readonly peerChatId?: number | null;
  readonly peerDisplayName?: string | null;
  readonly peerUsername?: string | null;
  readonly peerAvatarDataUrl?: string | null;
  readonly botUsername?: string | null;
  readonly botAvatarDataUrl?: string | null;
  readonly peerIsGroup?: boolean;
}

interface NormalizedMessage {
  readonly id: string;
  readonly role: 'user' | 'assistant' | 'system';
  readonly content: string;
  readonly createdAtMs: number;
  readonly model?: string | null;
  readonly status: 'complete' | 'streaming' | 'cancelled' | 'error';
  readonly error?: string | null;
  readonly attachments?: readonly HermesChatAttachmentSummary[];
  readonly toolInvocations?: readonly HermesToolInvocation[];
  readonly reasoning?: string | null;
  readonly thinkingStartedAtMs?: number | null;
  readonly thinkingDurationMs?: number | null;
  readonly senderName?: string | null;
  readonly senderUsername?: string | null;
  readonly senderAvatarDataUrl?: string | null;
  readonly senderIsExternal?: boolean;
}

interface StreamingOverlayState {
  readonly conversationId: string;
  readonly messageId: string;
  readonly content: string;
  readonly model?: string | null;
  readonly toolInvocations: readonly HermesToolInvocation[];
  readonly reasoning: string;
  readonly thinkingStartedAtMs: number;
  readonly thinkingDurationMs: number | null;
}

interface NormalizedStreamEvt {
  readonly conversationId: string;
  readonly messageId: string;
  readonly delta: string;
  readonly reasoningDelta: string;
  readonly done: boolean;
  readonly cancelled: boolean;
  readonly error: string | null;
  readonly fullText?: string;
  readonly toolInvocation: HermesToolInvocation | null;
  readonly contextUsage: HermesContextUsage | null;
  readonly title: string | null;
}

interface ChatClientCache {
  conversations: readonly NormalizedSummary[] | null;
  activeConvId: string | null;
  messagesByConvId: Map<string, readonly NormalizedMessage[]>;
}

const chatClientCacheByBridge = new WeakMap<object, ChatClientCache>();
const MAX_CACHED_CONVERSATIONS = 20;

function setCachedMessages(
  cache: ChatClientCache,
  convId: string,
  messages: readonly NormalizedMessage[],
): void {
  if (cache.messagesByConvId.has(convId)) {
    cache.messagesByConvId.delete(convId);
  }
  cache.messagesByConvId.set(convId, messages);
  while (cache.messagesByConvId.size > MAX_CACHED_CONVERSATIONS) {
    const oldestKey = cache.messagesByConvId.keys().next().value;
    if (typeof oldestKey !== 'string') break;
    cache.messagesByConvId.delete(oldestKey);
  }
}

function getChatClientCache(bridge: object): ChatClientCache {
  let entry = chatClientCacheByBridge.get(bridge);
  if (!entry) {
    entry = {
      conversations: null,
      activeConvId: null,
      messagesByConvId: new Map(),
    };
    chatClientCacheByBridge.set(bridge, entry);
  }
  return entry;
}

function tFallback(
  tr: { readonly t: (key: never, params?: Record<string, string | number>) => string },
  key: string,
  fallback: string,
  params?: Record<string, string | number>,
): string {
  const res = tr.t(key as never, params);
  if (res !== key) return res;
  if (!params) return fallback;
  return Object.entries(params).reduce(
    (acc, [k, v]) => acc.replace(new RegExp(`\\{${k}\\}`, 'g'), String(v)),
    fallback,
  );
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null;
}

function parseTimestampMs(rawMs: unknown, rawIso: unknown, fallbackMs: number): number {
  if (typeof rawMs === 'number' && Number.isFinite(rawMs) && rawMs > 0) {
    return rawMs;
  }
  if (typeof rawIso === 'string' && rawIso.trim().length > 0) {
    const parsed = Date.parse(rawIso);
    if (Number.isFinite(parsed) && parsed > 0) {
      return parsed;
    }
  }
  return fallbackMs;
}

function classifyToolSource(
  toolName: string,
  explicitSource?: unknown,
): HermesToolSource {
  if (explicitSource === 'dictator_liberated_mcp') {
    return 'dictator_liberated_mcp';
  }
  const lower = toolName.trim().toLowerCase();
  if (
    lower.startsWith('mcp__dictator_liberated_host_bridge__') ||
    lower.startsWith('dictator_liberated_host_bridge:') ||
    lower.startsWith('dictator_liberated_') ||
    lower.startsWith('telegram_') ||
    lower.startsWith('memory_') ||
    DICTATOR_LIBERATED_MCP_EXACT_TOOLS.has(lower)
  ) {
    return 'dictator_liberated_mcp';
  }
  return explicitSource === 'standard' ? 'standard' : 'standard';
}

function normalizeToolInvocation(raw: unknown): HermesToolInvocation | null {
  if (!isRecord(raw)) return null;
  const toolName =
    typeof raw.toolName === 'string'
      ? raw.toolName
      : typeof raw.tool_name === 'string'
        ? raw.tool_name
        : '';
  if (!toolName) return null;
  const source = classifyToolSource(toolName, raw.source);
  const rawStatus = typeof raw.status === 'string' ? raw.status : 'completed';
  const status: HermesToolInvocationStatus =
    rawStatus === 'running' ||
    rawStatus === 'awaiting_approval' ||
    rawStatus === 'error' ||
    rawStatus === 'completed'
      ? rawStatus
      : 'completed';
  const displayName =
    typeof raw.displayName === 'string' && raw.displayName.trim()
      ? raw.displayName
      : typeof raw.display_name === 'string' && raw.display_name.trim()
        ? raw.display_name
        : toolName;
  const mcpServer =
    typeof raw.mcpServer === 'string'
      ? raw.mcpServer
      : typeof raw.mcp_server === 'string'
        ? raw.mcp_server
        : source === 'dictator_liberated_mcp'
          ? 'dictator_liberated_host_bridge'
          : null;
  const startedAtMs =
    typeof raw.startedAtMs === 'number'
      ? raw.startedAtMs
      : typeof raw.started_at_ms === 'number'
        ? raw.started_at_ms
        : Date.now();
  const finishedAtMs =
    typeof raw.finishedAtMs === 'number'
      ? raw.finishedAtMs
      : typeof raw.finished_at_ms === 'number'
        ? raw.finished_at_ms
        : null;
  return {
    id: typeof raw.id === 'string' && raw.id ? raw.id : `tool-${toolName}-${startedAtMs}`,
    toolName,
    displayName,
    source,
    mcpServer,
    status,
    startedAtMs,
    finishedAtMs,
    summary: typeof raw.summary === 'string' ? raw.summary : null,
    isError: raw.isError === true || raw.is_error === true || status === 'error',
  };
}

function normalizeContextUsage(raw: unknown): HermesContextUsage | null {
  if (!isRecord(raw)) return null;
  const usedTokens =
    typeof raw.usedTokens === 'number'
      ? raw.usedTokens
      : typeof raw.used_tokens === 'number'
        ? raw.used_tokens
        : null;
  const contextWindow =
    typeof raw.contextWindow === 'number'
      ? raw.contextWindow
      : typeof raw.context_window === 'number'
        ? raw.context_window
        : null;
  if (usedTokens === null || contextWindow === null) return null;
  const promptTokens =
    typeof raw.promptTokens === 'number'
      ? raw.promptTokens
      : typeof raw.prompt_tokens === 'number'
        ? raw.prompt_tokens
        : usedTokens;
  const completionTokens =
    typeof raw.completionTokens === 'number'
      ? raw.completionTokens
      : typeof raw.completion_tokens === 'number'
        ? raw.completion_tokens
        : 0;
  const remainingTokens =
    typeof raw.remainingTokens === 'number'
      ? raw.remainingTokens
      : typeof raw.remaining_tokens === 'number'
        ? raw.remaining_tokens
        : Math.max(0, contextWindow - usedTokens);
  return {
    usedTokens,
    promptTokens,
    completionTokens,
    contextWindow,
    remainingTokens,
    estimated: raw.estimated === true,
  };
}

function normalizeAttachmentSummary(raw: unknown): HermesChatAttachmentSummary | null {
  if (!isRecord(raw)) return null;
  const name = typeof raw.name === 'string' ? raw.name : '';
  if (!name) return null;
  const kind: HermesChatAttachmentSummary['kind'] = raw.kind === 'image' ? 'image' : 'file';
  const preview = raw.previewDataUrl ?? raw.preview_data_url;
  return {
    id: typeof raw.id === 'string' && raw.id ? raw.id : `att-${name}`,
    name,
    mimeType:
      typeof raw.mimeType === 'string'
        ? raw.mimeType
        : typeof raw.mime_type === 'string'
          ? raw.mime_type
          : 'application/octet-stream',
    sizeBytes:
      typeof raw.sizeBytes === 'number'
        ? raw.sizeBytes
        : typeof raw.size_bytes === 'number'
          ? raw.size_bytes
          : 0,
    kind,
    previewDataUrl: typeof preview === 'string' ? preview : null,
  };
}

function upsertToolInvocation(
  list: readonly HermesToolInvocation[],
  incoming: HermesToolInvocation,
): readonly HermesToolInvocation[] {
  const idx = list.findIndex(
    (t) =>
      t.id === incoming.id ||
      (incoming.toolName === 'context_compact' && t.id === 'compact-optimistic'),
  );
  if (idx >= 0) {
    const copy = [...list];
    copy[idx] = incoming;
    return copy;
  }
  return [...list, incoming];
}

function sanitizeVisibleLabel(raw: unknown): string | null {
  if (typeof raw !== 'string') return null;
  const cleaned = raw
    .replace(/[\p{Cf}\p{Cc}\p{Cs}\u115F\u1160\u17B4\u17B5\u2800\u3164\uFE00-\uFE0F\uFFA0]+/gu, '')
    .replace(/\s+/g, ' ')
    .trim();
  return cleaned.length > 0 ? cleaned : null;
}

function normalizeSummary(raw: unknown): NormalizedSummary {
  const rec = isRecord(raw) ? raw : {};
  const now = Date.now();
  const createdAtMs = parseTimestampMs(rec.createdAtMs ?? rec.created_at_ms, rec.createdAtIso ?? rec.created_at_iso, now);
  const updatedAtMs = parseTimestampMs(rec.updatedAtMs ?? rec.updated_at_ms, rec.updatedAtIso ?? rec.updated_at_iso, createdAtMs);
  const channel: HermesConversationChannel = rec.channel === 'telegram' ? 'telegram' : 'desktop';
  const providerId = rec.providerId ?? rec.provider_id;
  const titleAuto = rec.titleAutoGenerated ?? rec.title_auto_generated;
  const rawWorkingDir = rec.workingDir ?? rec.working_dir;
  const workingDir =
    typeof rawWorkingDir === 'string' && rawWorkingDir.trim().length > 0
      ? rawWorkingDir.trim()
      : null;
  const rawPeerChatId = rec.peerChatId ?? rec.peer_chat_id;
  const peerChatId =
    typeof rawPeerChatId === 'number' && Number.isFinite(rawPeerChatId)
      ? rawPeerChatId
      : null;
  const rawPeerDisplayName = rec.peerDisplayName ?? rec.peer_display_name;
  const peerDisplayName = sanitizeVisibleLabel(rawPeerDisplayName);
  const rawPeerUsername = rec.peerUsername ?? rec.peer_username;
  const peerUsername = sanitizeVisibleLabel(rawPeerUsername);
  const rawPeerAvatar = rec.peerAvatarDataUrl ?? rec.peer_avatar_data_url;
  const peerAvatarDataUrl =
    typeof rawPeerAvatar === 'string' && rawPeerAvatar.trim().startsWith('data:image/')
      ? rawPeerAvatar.trim()
      : null;
  const rawBotUsername = rec.botUsername ?? rec.bot_username;
  const botUsername = sanitizeVisibleLabel(rawBotUsername);
  const rawBotAvatar = rec.botAvatarDataUrl ?? rec.bot_avatar_data_url;
  const botAvatarDataUrl =
    typeof rawBotAvatar === 'string' && rawBotAvatar.trim().startsWith('data:image/')
      ? rawBotAvatar.trim()
      : null;
  const rawPeerIsGroup = rec.peerIsGroup ?? rec.peer_is_group;
  const peerIsGroup = typeof rawPeerIsGroup === 'boolean' ? rawPeerIsGroup : undefined;
  return {
    id: typeof rec.id === 'string' ? rec.id : '',
    title: typeof rec.title === 'string' && rec.title.trim() ? rec.title : 'New chat',
    channel,
    updatedAtMs,
    createdAtMs,
    messageCount:
      typeof rec.messageCount === 'number'
        ? rec.messageCount
        : typeof rec.message_count === 'number'
          ? rec.message_count
          : 0,
    lastMessagePreview:
      typeof rec.lastMessagePreview === 'string'
        ? rec.lastMessagePreview
        : typeof rec.last_message_preview === 'string'
          ? rec.last_message_preview
          : '',
    model: typeof rec.model === 'string' ? rec.model : null,
    providerId: typeof providerId === 'string' ? providerId : null,
    titleAutoGenerated: typeof titleAuto === 'boolean' ? titleAuto : false,
    contextUsage: normalizeContextUsage(rec.contextUsage ?? rec.context_usage),
    workingDir,
    ...(peerChatId !== null ? { peerChatId } : {}),
    ...(peerDisplayName ? { peerDisplayName } : {}),
    ...(peerUsername ? { peerUsername } : {}),
    ...(peerAvatarDataUrl ? { peerAvatarDataUrl } : {}),
    ...(botUsername ? { botUsername } : {}),
    ...(botAvatarDataUrl ? { botAvatarDataUrl } : {}),
    ...(peerIsGroup !== undefined ? { peerIsGroup } : {}),
  };
}

function stripUntrustedFenceTags(raw: string): string {
  let current = raw.trim();
  for (let i = 0; i < 4; i += 1) {
    const match = current.match(
      /^<(untrusted_(?:data_)?[0-9a-zA-Z_]+)(?:\s+[^>]*)?>\r?\n?([\s\S]*?)\r?\n?<\/\1>$/i,
    );
    if (!match || match[2] === undefined) {
      break;
    }
    current = match[2].trim();
  }
  return current;
}

function normalizeMessage(raw: unknown): NormalizedMessage {
  const rec = isRecord(raw) ? raw : {};
  const role: NormalizedMessage['role'] =
    rec.role === 'user' ? 'user' : rec.role === 'system' ? 'system' : 'assistant';
  const rawStatus = typeof rec.status === 'string' ? rec.status : 'complete';
  const status: NormalizedMessage['status'] =
    rawStatus === 'streaming' || rawStatus === 'pending'
      ? 'streaming'
      : rawStatus === 'cancelled'
        ? 'cancelled'
        : rawStatus === 'error'
          ? 'error'
          : 'complete';
  const attachments = Array.isArray(rec.attachments)
    ? rec.attachments
        .map(normalizeAttachmentSummary)
        .filter((a): a is HermesChatAttachmentSummary => a !== null)
    : undefined;
  const rawTools = rec.toolInvocations ?? rec.tool_invocations;
  const toolInvocations = Array.isArray(rawTools)
    ? rawTools
        .map(normalizeToolInvocation)
        .filter((t): t is HermesToolInvocation => t !== null)
    : undefined;
  const rawReasoning = rec.reasoning;
  const reasoning =
    typeof rawReasoning === 'string' && rawReasoning.trim().length > 0 ? rawReasoning : undefined;
  const rawThinkMs = rec.thinkingDurationMs ?? rec.thinking_duration_ms;
  const thinkingDurationMs =
    typeof rawThinkMs === 'number' && Number.isFinite(rawThinkMs) && rawThinkMs >= 0
      ? rawThinkMs
      : undefined;
  const rawSenderName = rec.senderName ?? rec.sender_name;
  const senderName = sanitizeVisibleLabel(rawSenderName);
  const rawSenderUsername = rec.senderUsername ?? rec.sender_username;
  const senderUsername = sanitizeVisibleLabel(rawSenderUsername);
  const rawSenderAvatar = rec.senderAvatarDataUrl ?? rec.sender_avatar_data_url;
  const senderAvatarDataUrl =
    typeof rawSenderAvatar === 'string' && rawSenderAvatar.trim().startsWith('data:image/')
      ? rawSenderAvatar.trim()
      : null;
  const rawSenderIsExternal = rec.senderIsExternal ?? rec.sender_is_external;
  const senderIsExternal =
    typeof rawSenderIsExternal === 'boolean' ? rawSenderIsExternal : undefined;
  return {
    id: typeof rec.id === 'string' ? rec.id : `msg-${Date.now()}`,
    role,
    content: typeof rec.content === 'string' ? stripUntrustedFenceTags(rec.content) : '',
    createdAtMs: parseTimestampMs(rec.createdAtMs ?? rec.created_at_ms, rec.createdAtIso ?? rec.created_at_iso, Date.now()),
    model: typeof rec.model === 'string' ? rec.model : null,
    status,
    error: typeof rec.error === 'string' ? rec.error : null,
    ...(attachments && attachments.length > 0 ? { attachments } : {}),
    ...(toolInvocations && toolInvocations.length > 0 ? { toolInvocations } : {}),
    ...(reasoning !== undefined ? { reasoning } : {}),
    ...(thinkingDurationMs !== undefined ? { thinkingDurationMs } : {}),
    ...(senderName ? { senderName } : {}),
    ...(senderUsername ? { senderUsername } : {}),
    ...(senderAvatarDataUrl ? { senderAvatarDataUrl } : {}),
    ...(senderIsExternal !== undefined ? { senderIsExternal } : {}),
  };
}

function getPeerInitials(name?: string | null, username?: string | null): string {
  const cleanName = sanitizeVisibleLabel(name) ?? '';
  if (cleanName.length > 0) {
    const parts = cleanName.split(/\s+/).filter(Boolean);
    const first = parts[0];
    const second = parts[1];
    if (first && second) {
      const a = Array.from(first)[0] ?? '';
      const b = Array.from(second)[0] ?? '';
      return `${a}${b}`.toUpperCase();
    }
    return Array.from(cleanName).slice(0, 2).join('').toUpperCase();
  }
  const cleanHandle = (sanitizeVisibleLabel(username) ?? '').replace(/^@+/, '');
  if (cleanHandle.length > 0) {
    return Array.from(cleanHandle).slice(0, 2).join('').toUpperCase();
  }
  return 'TG';
}

const PEER_MONOGRAM_PALETTE = [
  '#4f46e5',
  '#0d9488',
  '#d97706',
  '#e11d48',
  '#7c3aed',
  '#0284c7',
  '#059669',
  '#ea580c',
] as const;

function getPeerMonogramColor(name?: string | null, username?: string | null): string | null {
  const seed = (username?.trim() || name?.trim() || '').toLowerCase();
  if (!seed) return null;
  let hash = 2166136261;
  for (let i = 0; i < seed.length; i += 1) {
    hash ^= seed.charCodeAt(i);
    hash = Math.imul(hash, 16777619);
  }
  return (
    PEER_MONOGRAM_PALETTE[(hash >>> 0) % PEER_MONOGRAM_PALETTE.length] ?? PEER_MONOGRAM_PALETTE[0]
  );
}

interface TelegramPeerAvatarProps {
  readonly name?: string | null;
  readonly username?: string | null;
  readonly avatarDataUrl?: string | null;
  readonly botAvatarDataUrl?: string | null;
  readonly isGroup?: boolean;
  readonly size: number;
  readonly showTelegramBadge?: boolean;
  readonly testId?: string;
}

const TelegramPeerAvatar = memo(function TelegramPeerAvatar({
  name,
  username,
  avatarDataUrl,
  botAvatarDataUrl,
  isGroup = false,
  size,
  showTelegramBadge = false,
  testId,
}: TelegramPeerAvatarProps) {
  const safeSrc =
    typeof avatarDataUrl === 'string' && avatarDataUrl.startsWith('data:image/')
      ? avatarDataUrl
      : null;
  const safeBotSrc =
    typeof botAvatarDataUrl === 'string' && botAvatarDataUrl.startsWith('data:image/')
      ? botAvatarDataUrl
      : null;
  const [failedSrc, setFailedSrc] = useState<string | null>(null);
  const [failedBotSrc, setFailedBotSrc] = useState<string | null>(null);
  const showImage = Boolean(safeSrc && failedSrc !== safeSrc);
  const showBotBadge = Boolean(safeBotSrc && failedBotSrc !== safeBotSrc);
  const label = [name, username].filter(Boolean).join(' ') || 'Telegram';
  const initials = getPeerInitials(name, username);
  const monogramColor = !showImage ? getPeerMonogramColor(name, username) : null;
  const badgeSize = size <= 24 ? 11 : 13;

  return (
    <span
      className="sen-chat-peer-avatar"
      style={{
        width: size,
        height: size,
        fontSize: Math.max(9, Math.round(size * 0.38)),
        ...(monogramColor ? { backgroundColor: monogramColor, color: '#ffffff' } : {}),
      }}
      title={label}
      data-group={isGroup ? 'true' : undefined}
      data-monogram-color={monogramColor ?? undefined}
      data-testid={testId}
    >
      {showImage && safeSrc ? (
        <img
          src={safeSrc}
          alt={label}
          className="sen-chat-peer-avatar-img"
          onError={() => {
            setFailedSrc(safeSrc);
          }}
        />
      ) : (
        <span className="sen-chat-peer-avatar-fallback" aria-hidden="true">
          {initials}
        </span>
      )}
      {showTelegramBadge ? (
        showBotBadge && safeBotSrc ? (
          <span
            className="sen-tg-avatar-bot-badge"
            style={{ width: badgeSize, height: badgeSize }}
            aria-hidden="true"
          >
            <img
              src={safeBotSrc}
              alt=""
              className="sen-tg-avatar-bot-badge-img"
              onError={() => {
                setFailedBotSrc(safeBotSrc);
              }}
            />
          </span>
        ) : (
          <span className="sen-chat-peer-avatar-tg-badge" aria-hidden="true">
            <TelegramPaperPlaneIcon size={Math.max(7, Math.round(size * 0.32))} />
          </span>
        )
      ) : null}
    </span>
  );
});

function normalizeDetail(raw: unknown): {
  readonly summary: NormalizedSummary;
  readonly messages: readonly NormalizedMessage[];
  readonly queued?: boolean;
} {
  const rec = isRecord(raw) ? raw : {};
  const summarySource = rec.summary ?? rec.conversation ?? rec;
  const summary = normalizeSummary(summarySource);
  const messages = Array.isArray(rec.messages) ? rec.messages.map(normalizeMessage) : [];
  return {
    summary,
    messages,
    ...(rec.queued === true ? { queued: true } : {}),
  };
}

function normalizeStreamEvt(raw: unknown): NormalizedStreamEvt {
  const rec = isRecord(raw) ? raw : {};
  const kind = typeof rec.kind === 'string' ? rec.kind.toLowerCase() : '';
  const error = typeof rec.error === 'string' && rec.error.length > 0 ? rec.error : null;
  const cancelled = rec.cancelled === true || kind === 'cancelled';
  const done = rec.done === true || kind === 'done' || cancelled || error !== null;
  return {
    conversationId:
      typeof rec.conversationId === 'string'
        ? rec.conversationId
        : typeof rec.conversation_id === 'string'
          ? rec.conversation_id
          : '',
    messageId:
      typeof rec.messageId === 'string'
        ? rec.messageId
        : typeof rec.message_id === 'string'
          ? rec.message_id
          : '',
    delta: typeof rec.delta === 'string' ? rec.delta : '',
    reasoningDelta:
      typeof rec.reasoningDelta === 'string'
        ? rec.reasoningDelta
        : typeof rec.reasoning_delta === 'string'
          ? rec.reasoning_delta
          : '',
    done,
    cancelled,
    error,
    fullText: typeof rec.fullText === 'string' ? rec.fullText : undefined,
    toolInvocation: normalizeToolInvocation(rec.toolInvocation ?? rec.tool_invocation),
    contextUsage: normalizeContextUsage(rec.contextUsage ?? rec.context_usage),
    title: typeof rec.title === 'string' && rec.title.trim() ? rec.title.trim() : null,
  };
}

function mapProviderKindToIcon(kind: ProviderKind | undefined): ProviderIconId | null {
  switch (kind) {
    case 'normahub':
      return 'normahub';
    case 'openai':
      return 'openai';
    case 'anthropic':
      return 'anthropic';
    case 'openrouter':
      return 'openrouter';
    case 'xai':
      return 'xai';
    case 'ollama-cloud':
    case 'local-ollama':
      return 'ollama';
    case 'local-lmstudio':
      return 'lmstudio';
    case 'local-omniroute':
    case 'custom-endpoint':
      return 'custom';
    default:
      return null;
  }
}

function formatVmPhaseLabel(
  phase: VmPhase,
  tr: { readonly t: (key: never) => string },
): string {
  switch (phase) {
    case 'Ready':
      return tFallback(tr, 'chat.status.hermesReady', 'Assistant Ready');
    case 'Starting':
      return tFallback(tr, 'vm.phase.starting', 'Starting…');
    case 'Provisioning':
      return tFallback(tr, 'vm.phase.provisioning', 'Setting up…');
    case 'InstallingPlugin':
      return tFallback(tr, 'vm.phase.installingPlugin', 'Installing add-on…');
    case 'Failed':
      return tFallback(tr, 'vm.phase.failed', 'Error');
    case 'NotProvisioned':
    case 'Stopped':
    default:
      return tFallback(tr, 'chat.status.computerStopped', 'Virtual Computer Stopped');
  }
}

function formatRelativeTime(tsMs: number, locale: SupportedLocale): string {
  const diff = Math.max(0, Date.now() - tsMs);
  if (diff < 60_000) return 'now';
  if (diff < 3_600_000) return `${Math.floor(diff / 60_000)}m`;
  if (diff < 86_400_000) return `${Math.floor(diff / 3_600_000)}h`;
  if (diff < 7 * 86_400_000) return `${Math.floor(diff / 86_400_000)}d`;
  try {
    return new Date(tsMs).toLocaleDateString(locale, { month: 'short', day: 'numeric' });
  } catch {
    return new Date(tsMs).toLocaleDateString('en', { month: 'short', day: 'numeric' });
  }
}

function formatMessageTimestamp(tsMs: number, locale: SupportedLocale): string {
  const dt = new Date(tsMs);
  const today = new Date();
  today.setHours(0, 0, 0, 0);
  const isToday = tsMs >= today.getTime();
  try {
    if (isToday) {
      return dt.toLocaleTimeString(locale, { hour: '2-digit', minute: '2-digit' });
    }
    return dt.toLocaleString(locale, {
      month: 'short',
      day: 'numeric',
      hour: '2-digit',
      minute: '2-digit',
    });
  } catch {
    return dt.toLocaleTimeString('en', { hour: '2-digit', minute: '2-digit' });
  }
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function formatCompactTokens(tokens: number): string {
  if (tokens >= 1_000_000) return `${(tokens / 1_000_000).toFixed(1)}M`;
  if (tokens >= 1_000) return `${(tokens / 1_000).toFixed(1)}K`;
  return String(Math.max(0, Math.round(tokens)));
}

function extractHostLabel(baseUrl?: string): string | null {
  if (!baseUrl) return null;
  try {
    const u = new URL(baseUrl);
    return u.host || null;
  } catch {
    return null;
  }
}

function formatProviderRoutingText(
  primaryModelId: string,
  account: ProviderAccount | null,
  fallbackProviderId: string | null,
): string {
  const modelLabel = primaryModelId || '—';
  if (!account) {
    return fallbackProviderId ? `${modelLabel} · ${fallbackProviderId}` : modelLabel;
  }
  const host = extractHostLabel(account.baseUrl);
  if (account.kind === 'custom-endpoint') {
    return host
      ? `${modelLabel} (${account.displayName}) · ${host}`
      : `${modelLabel} (${account.displayName})`;
  }
  if (account.authMethod === 'local-loopback' && host) {
    return `${modelLabel} · ${account.displayName} (${host})`;
  }
  return `${modelLabel} · ${account.displayName}`;
}

function formatEffortLabel(
  effort: ReasoningEffort,
  tr: { readonly t: (key: never) => string },
): string {
  switch (effort) {
    case 'none':
      return tFallback(tr, 'chat.effort.none', 'Off');
    case 'minimal':
      return tFallback(tr, 'chat.effort.minimal', 'Minimal');
    case 'low':
      return tFallback(tr, 'chat.effort.low', 'Low');
    case 'medium':
      return tFallback(tr, 'chat.effort.medium', 'Medium');
    case 'high':
      return tFallback(tr, 'chat.effort.high', 'High');
    case 'extra-high':
      return tFallback(tr, 'chat.effort.extraHigh', 'Extra High');
    case 'max':
      return tFallback(tr, 'chat.effort.max', 'Max');
  }
}

type EffortTier = 'off' | 'low' | 'medium' | 'high' | 'max';

function getEffortTier(effort: ReasoningEffort): EffortTier {
  switch (effort) {
    case 'none':
      return 'off';
    case 'minimal':
    case 'low':
      return 'low';
    case 'medium':
      return 'medium';
    case 'high':
      return 'high';
    case 'extra-high':
    case 'max':
      return 'max';
  }
}

type DateGroupKey = 'today' | 'yesterday' | 'previous7Days' | 'older';

function resolveDateGroup(tsMs: number, todayStartMs: number): DateGroupKey {
  if (tsMs >= todayStartMs) return 'today';
  if (tsMs >= todayStartMs - 86_400_000) return 'yesterday';
  if (tsMs >= todayStartMs - 7 * 86_400_000) return 'previous7Days';
  return 'older';
}

function sanitizeHref(raw: string): string | null {
  try {
    const url = new URL(raw);
    if ((url.protocol === 'https:' || url.protocol === 'http:') && !url.username && !url.password) {
      return url.href;
    }
  } catch {
    // Invalid links remain plain text.
  }
  return null;
}

function readFileAsAttachment(file: File): Promise<HermesChatAttachmentInput> {
  const isImage = file.type.startsWith('image/');
  const id = `att-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = () => {
      reject(new Error(`Failed to read ${file.name}`));
    };
    if (isImage) {
      reader.onload = () => {
        const dataUrl = typeof reader.result === 'string' ? reader.result : '';
        const commaIdx = dataUrl.indexOf(',');
        const base64Data = commaIdx >= 0 ? dataUrl.slice(commaIdx + 1) : dataUrl;
        resolve({
          id,
          name: file.name,
          mimeType: file.type || 'image/png',
          sizeBytes: file.size,
          kind: 'image',
          base64Data,
          previewDataUrl: dataUrl,
        });
      };
      reader.readAsDataURL(file);
      return;
    }

    const isTextLike =
      file.type.startsWith('text/') ||
      /\.(txt|md|json|ts|tsx|js|jsx|py|rs|toml|yaml|yml|csv|log|sh|css|html|xml)$/i.test(
        file.name,
      );

    if (isTextLike && file.size <= 1024 * 1024) {
      reader.onload = () => {
        const textContent = typeof reader.result === 'string' ? reader.result : '';
        resolve({
          id,
          name: file.name,
          mimeType: file.type || 'text/plain',
          sizeBytes: file.size,
          kind: 'file',
          textContent,
        });
      };
      reader.readAsText(file);
    } else {
      reader.onload = () => {
        const dataUrl = typeof reader.result === 'string' ? reader.result : '';
        const commaIdx = dataUrl.indexOf(',');
        const base64Data = commaIdx >= 0 ? dataUrl.slice(commaIdx + 1) : dataUrl;
        resolve({
          id,
          name: file.name,
          mimeType: file.type || 'application/octet-stream',
          sizeBytes: file.size,
          kind: 'file',
          base64Data,
        });
      };
      reader.readAsDataURL(file);
    }
  });
}

/* ============================================================================
 * Safe Markdown Renderer (Paragraphs, Lists, Headings, Inline, Code Blocks)
 * ============================================================================ */

interface CodeBlockProps {
  readonly language: string;
  readonly code: string;
  readonly copyLabel: string;
  readonly copiedLabel: string;
}

const CodeBlock = memo(function CodeBlock({
  language,
  code,
  copyLabel,
  copiedLabel,
}: CodeBlockProps) {
  const [copied, setCopied] = useState(false);
  const copyTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  const handleCopy = () => {
    const clip = typeof navigator !== 'undefined' ? navigator.clipboard : undefined;
    if (clip) {
      void clip.writeText(code).catch(() => undefined);
    }
    setCopied(true);
    if (copyTimerRef.current !== null) {
      window.clearTimeout(copyTimerRef.current);
    }
    copyTimerRef.current = window.setTimeout(() => {
      copyTimerRef.current = null;
      setCopied(false);
    }, 1500);
  };

  return (
    <div className="sen-chat-codeblock">
      <div className="sen-chat-codeblock-head">
        <span>{language || 'code'}</span>
        <button type="button" className="sen-chat-codeblock-copy" onClick={handleCopy}>
          {copied ? <CheckIcon size={14} /> : <CopyIcon size={14} />}
          <span>{copied ? copiedLabel : copyLabel}</span>
        </button>
      </div>
      <pre className="sen-chat-codeblock-pre">
        <code>{code}</code>
      </pre>
    </div>
  );
});

function renderInlineNodes(
  text: string,
  onOpenUrl: (url: string) => void,
  keyPrefix: string,
): ReactNode[] {
  const nodes: ReactNode[] = [];
  const tokenRegex =
    /`([^`]+)`|\[([^\]]+)\]\((https?:\/\/[^\s)]+)\)|\*\*([^*]+)\*\*|\*([^*\n]+)\*|(https?:\/\/[^\s<>"')]+)/g;
  let lastIndex = 0;
  let match: RegExpExecArray | null = tokenRegex.exec(text);
  let partIdx = 0;

  while (match !== null) {
    if (match.index > lastIndex) {
      nodes.push(text.slice(lastIndex, match.index));
    }

    const key = `${keyPrefix}-${partIdx}`;
    partIdx += 1;

    if (match[1] !== undefined) {
      nodes.push(
        <code key={key} className="sen-chat-inline-code">
          {match[1]}
        </code>,
      );
    } else if (match[2] !== undefined && match[3] !== undefined) {
      const safeUrl = sanitizeHref(match[3]);
      if (safeUrl) {
        nodes.push(
          <a
            key={key}
            href={safeUrl}
            className="sen-chat-link"
            rel="noopener noreferrer"
            onClick={(e) => {
              e.preventDefault();
              onOpenUrl(safeUrl);
            }}
          >
            {match[2]}
          </a>,
        );
      } else {
        nodes.push(match[0]);
      }
    } else if (match[4] !== undefined) {
      nodes.push(<strong key={key}>{match[4]}</strong>);
    } else if (match[5] !== undefined) {
      nodes.push(<em key={key}>{match[5]}</em>);
    } else if (match[6] !== undefined) {
      const safeUrl = sanitizeHref(match[6]);
      if (safeUrl) {
        nodes.push(
          <a
            key={key}
            href={safeUrl}
            className="sen-chat-link"
            rel="noopener noreferrer"
            onClick={(e) => {
              e.preventDefault();
              onOpenUrl(safeUrl);
            }}
          >
            {safeUrl}
          </a>,
        );
      } else {
        nodes.push(match[0]);
      }
    }

    lastIndex = match.index + match[0].length;
    match = tokenRegex.exec(text);
  }

  if (lastIndex < text.length) {
    nodes.push(text.slice(lastIndex));
  }
  return nodes;
}

type MarkdownSegment =
  | { readonly kind: 'code'; readonly language: string; readonly code: string }
  | { readonly kind: 'text'; readonly text: string };

function splitCodeFences(markdown: string): MarkdownSegment[] {
  const segments: MarkdownSegment[] = [];
  const lines = markdown.split('\n');
  let inCode = false;
  let lang = '';
  let codeLines: string[] = [];
  let textLines: string[] = [];

  for (const line of lines) {
    const fenceMatch = /^```([a-zA-Z0-9_+-]*)\s*$/.exec(line.trimEnd());
    if (fenceMatch) {
      if (!inCode) {
        if (textLines.length > 0) {
          segments.push({ kind: 'text', text: textLines.join('\n') });
          textLines = [];
        }
        inCode = true;
        lang = fenceMatch[1] ?? '';
        codeLines = [];
      } else {
        segments.push({ kind: 'code', language: lang, code: codeLines.join('\n') });
        inCode = false;
        lang = '';
        codeLines = [];
      }
    } else if (inCode) {
      codeLines.push(line);
    } else {
      textLines.push(line);
    }
  }

  if (inCode) {
    segments.push({ kind: 'code', language: lang, code: codeLines.join('\n') });
  } else if (textLines.length > 0) {
    segments.push({ kind: 'text', text: textLines.join('\n') });
  }

  return segments;
}

interface ParsedDiffLine {
  readonly kind: 'add' | 'del' | 'hunk' | 'meta' | 'ctx';
  readonly sign: string;
  readonly text: string;
}

interface ParsedGitDiff {
  readonly filePath: string | null;
  readonly added: number;
  readonly removed: number;
  readonly lines: readonly ParsedDiffLine[];
}

function parseGitDiff(raw: string, language?: string): ParsedGitDiff | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  const langLower = (language ?? '').trim().toLowerCase();
  const explicitDiffLang =
    langLower === 'diff' || langLower === 'patch' || langLower === 'git' || langLower === 'udiff';

  const rawLines = raw.replace(/\r\n/g, '\n').split('\n');
  const hasDiffHeader = rawLines.some(
    (l) =>
      l.startsWith('diff --git ') ||
      l.startsWith('+++ ') ||
      l.startsWith('--- ') ||
      l.startsWith('@@ -'),
  );
  if (!explicitDiffLang && !hasDiffHeader) {
    return null;
  }

  let filePath: string | null = null;
  let added = 0;
  let removed = 0;
  const parsed: ParsedDiffLine[] = [];

  for (const line of rawLines) {
    if (line.startsWith('diff --git ')) {
      const m = /\sb\/(.+)$/.exec(line);
      if (m?.[1] && !filePath) filePath = m[1].trim();
      parsed.push({ kind: 'meta', sign: '', text: line });
    } else if (line.startsWith('+++ ')) {
      const candidate = line.slice(4).trim().replace(/^b\//, '');
      if (candidate && candidate !== '/dev/null') filePath = candidate;
      parsed.push({ kind: 'meta', sign: '', text: line });
    } else if (line.startsWith('--- ')) {
      parsed.push({ kind: 'meta', sign: '', text: line });
    } else if (line.startsWith('@@')) {
      parsed.push({ kind: 'hunk', sign: '@@', text: line });
    } else if (line.startsWith('+')) {
      added += 1;
      parsed.push({ kind: 'add', sign: '+', text: line.slice(1) });
    } else if (line.startsWith('-')) {
      removed += 1;
      parsed.push({ kind: 'del', sign: '-', text: line.slice(1) });
    } else {
      parsed.push({
        kind: 'ctx',
        sign: ' ',
        text: line.startsWith(' ') ? line.slice(1) : line,
      });
    }
  }

  if (added === 0 && removed === 0 && !explicitDiffLang) {
    return null;
  }
  return { filePath, added, removed, lines: parsed };
}

interface GitDiffBlockProps {
  readonly diff: ParsedGitDiff;
  readonly rawText: string;
  readonly copyLabel?: string;
  readonly copiedLabel?: string;
  readonly compact?: boolean;
}

const GitDiffBlock = memo(function GitDiffBlock({
  diff,
  rawText,
  copyLabel = 'Copy',
  copiedLabel = 'Copied',
  compact = false,
}: GitDiffBlockProps) {
  const [copied, setCopied] = useState(false);
  const copyTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  const visibleLines = useMemo(
    () => diff.lines.filter((l) => l.kind !== 'meta'),
    [diff.lines],
  );

  return (
    <div
      className={`sen-chat-diff-block${compact ? ' is-compact' : ''}`}
      data-testid="chat-git-diff"
    >
      <div className="sen-chat-diff-head">
        <span className="sen-chat-diff-file" title={diff.filePath ?? 'diff'}>
          <EditIcon size={13} className="sen-chat-diff-file-icon" aria-hidden="true" />
          <span>{diff.filePath ?? 'diff'}</span>
        </span>
        <span className="sen-chat-diff-stats">
          {diff.added > 0 ? <span className="sen-chat-diff-stat-add">+{diff.added}</span> : null}
          {diff.removed > 0 ? <span className="sen-chat-diff-stat-del">-{diff.removed}</span> : null}
        </span>
        <button
          type="button"
          className="sen-chat-code-copy"
          onClick={() => {
            const clip = typeof navigator !== 'undefined' ? navigator.clipboard : undefined;
            if (clip) {
              void clip.writeText(rawText).catch(() => undefined);
            }
            setCopied(true);
            if (copyTimerRef.current !== null) {
              window.clearTimeout(copyTimerRef.current);
            }
            copyTimerRef.current = window.setTimeout(() => {
              copyTimerRef.current = null;
              setCopied(false);
            }, 1400);
          }}
        >
          {copied ? <CheckIcon size={12} /> : <CopyIcon size={12} />}
          <span>{copied ? copiedLabel : copyLabel}</span>
        </button>
      </div>
      <div className="sen-chat-diff-body" dir="ltr">
        {visibleLines.map((line, idx) => (
          <div key={idx} className={`sen-chat-diff-line is-${line.kind}`}>
            <span className="sen-chat-diff-gutter" aria-hidden="true">
              {line.kind === 'hunk' ? '' : line.sign}
            </span>
            <span className="sen-chat-diff-text">{line.text || ' '}</span>
          </div>
        ))}
      </div>
    </div>
  );
});

/**
 * Splits a streaming Markdown document at the last blank-line paragraph boundary (`\n\n`)
 * that lies outside any open fenced code block (` ``` `).
 * Already-completed blocks stay in `frozen` (memoized, never reparsed while the tail types),
 * so 60 fps smooth typing stays O(last block) with zero lag even on long responses.
 */
function splitFrozenMarkdownPrefix(content: string): {
  readonly frozen: string;
  readonly tail: string;
} {
  if (!content) {
    return { frozen: '', tail: '' };
  }
  let inFence = false;
  let lastSafeSplit = 0;
  let offset = 0;
  const len = content.length;

  while (offset < len) {
    const nl = content.indexOf('\n', offset);
    const lineEnd = nl === -1 ? len : nl;
    const line = content.slice(offset, lineEnd);
    const trimmed = line.trim();

    if (trimmed.startsWith('```')) {
      inFence = !inFence;
    } else if (!inFence && trimmed.length === 0 && nl !== -1) {
      lastSafeSplit = nl + 1;
    }

    if (nl === -1) break;
    offset = nl + 1;
  }

  if (lastSafeSplit <= 0 || lastSafeSplit >= len) {
    return { frozen: '', tail: content };
  }
  return {
    frozen: content.slice(0, lastSafeSplit),
    tail: content.slice(lastSafeSplit),
  };
}

interface MarkdownSegmentsViewProps {
  readonly content: string;
  readonly onOpenUrl: (url: string) => void;
  readonly copyLabel: string;
  readonly copiedLabel: string;
}

const MarkdownSegmentsView = memo(function MarkdownSegmentsView({
  content,
  onOpenUrl,
  copyLabel,
  copiedLabel,
}: MarkdownSegmentsViewProps) {
  const segments = useMemo(() => splitCodeFences(content), [content]);

  const renderTextBlock = (blockText: string, segIdx: number): ReactNode[] => {
    const lines = blockText.split('\n');
    const out: ReactNode[] = [];
    let i = 0;

    while (i < lines.length) {
      const line = lines[i] ?? '';
      const trimmed = line.trim();

      if (!trimmed) {
        i += 1;
        continue;
      }

      if (/^(-{3,}|\*{3,})$/.test(trimmed)) {
        out.push(<hr key={`hr-${segIdx}-${i}`} />);
        i += 1;
        continue;
      }

      const headingMatch = /^(#{1,3})\s+(.+)$/.exec(trimmed);
      if (headingMatch) {
        const level = headingMatch[1]?.length ?? 1;
        const headingText = headingMatch[2] ?? '';
        const children = renderInlineNodes(headingText, onOpenUrl, `h-${segIdx}-${i}`);
        if (level === 1) out.push(<h1 key={`h1-${segIdx}-${i}`}>{children}</h1>);
        else if (level === 2) out.push(<h2 key={`h2-${segIdx}-${i}`}>{children}</h2>);
        else out.push(<h3 key={`h3-${segIdx}-${i}`}>{children}</h3>);
        i += 1;
        continue;
      }

      if (trimmed.startsWith('> ')) {
        const quoteLines: string[] = [];
        while (i < lines.length && (lines[i] ?? '').trim().startsWith('> ')) {
          quoteLines.push((lines[i] ?? '').trim().slice(2));
          i += 1;
        }
        out.push(
          <blockquote key={`bq-${segIdx}-${i}`}>
            {renderInlineNodes(quoteLines.join(' '), onOpenUrl, `bq-${segIdx}-${i}`)}
          </blockquote>,
        );
        continue;
      }

      if (/^[-*]\s+/.test(trimmed)) {
        const items: string[] = [];
        while (i < lines.length && /^[-*]\s+/.test((lines[i] ?? '').trim())) {
          items.push((lines[i] ?? '').trim().replace(/^[-*]\s+/, ''));
          i += 1;
        }
        out.push(
          <ul key={`ul-${segIdx}-${i}`}>
            {items.map((item, idx) => (
              <li key={idx}>{renderInlineNodes(item, onOpenUrl, `ul-${segIdx}-${i}-${idx}`)}</li>
            ))}
          </ul>,
        );
        continue;
      }

      if (/^\d+\.\s+/.test(trimmed)) {
        const items: string[] = [];
        while (i < lines.length && /^\d+\.\s+/.test((lines[i] ?? '').trim())) {
          items.push((lines[i] ?? '').trim().replace(/^\d+\.\s+/, ''));
          i += 1;
        }
        out.push(
          <ol key={`ol-${segIdx}-${i}`}>
            {items.map((item, idx) => (
              <li key={idx}>{renderInlineNodes(item, onOpenUrl, `ol-${segIdx}-${i}-${idx}`)}</li>
            ))}
          </ol>,
        );
        continue;
      }

      const paraLines: string[] = [];
      while (i < lines.length) {
        const cur = (lines[i] ?? '').trim();
        if (
          !cur ||
          /^#{1,3}\s+/.test(cur) ||
          cur.startsWith('> ') ||
          /^[-*]\s+/.test(cur) ||
          /^\d+\.\s+/.test(cur) ||
          /^(-{3,}|\*{3,})$/.test(cur)
        ) {
          break;
        }
        paraLines.push(lines[i] ?? '');
        i += 1;
      }
      if (paraLines.length === 0) {
        paraLines.push(lines[i] ?? '');
        i += 1;
      }
      out.push(
        <p key={`p-${segIdx}-${i}`}>
          {paraLines.map((pLine, pIdx) => (
            <span key={pIdx}>
              {pIdx > 0 ? <br /> : null}
              {renderInlineNodes(pLine, onOpenUrl, `p-${segIdx}-${i}-${pIdx}`)}
            </span>
          ))}
        </p>,
      );
    }

    return out;
  };

  return (
    <>
      {segments.map((seg, idx) => {
        if (seg.kind === 'code') {
          const parsedDiff = parseGitDiff(seg.code, seg.language);
          if (parsedDiff) {
            return (
              <GitDiffBlock
                key={`df-${idx}`}
                diff={parsedDiff}
                rawText={seg.code}
                copyLabel={copyLabel}
                copiedLabel={copiedLabel}
              />
            );
          }
          return (
            <CodeBlock
              key={`cb-${idx}`}
              language={seg.language}
              code={seg.code}
              copyLabel={copyLabel}
              copiedLabel={copiedLabel}
            />
          );
        }
        return <div key={`tx-${idx}`}>{renderTextBlock(seg.text, idx)}</div>;
      })}
    </>
  );
});

interface MarkdownContentProps {
  readonly content: string;
  readonly onOpenUrl: (url: string) => void;
  readonly copyLabel: string;
  readonly copiedLabel: string;
  readonly streaming?: boolean;
}

const MarkdownContent = memo(function MarkdownContent({
  content,
  onOpenUrl,
  copyLabel,
  copiedLabel,
  streaming = false,
}: MarkdownContentProps) {
  const split = useMemo(
    () => (streaming ? splitFrozenMarkdownPrefix(content) : null),
    [content, streaming],
  );

  return (
    <div className="sen-chat-md">
      {split ? (
        <>
          {split.frozen ? (
            <MarkdownSegmentsView
              content={split.frozen}
              onOpenUrl={onOpenUrl}
              copyLabel={copyLabel}
              copiedLabel={copiedLabel}
            />
          ) : null}
          {split.tail ? (
            <MarkdownSegmentsView
              content={split.tail}
              onOpenUrl={onOpenUrl}
              copyLabel={copyLabel}
              copiedLabel={copiedLabel}
            />
          ) : null}
        </>
      ) : (
        <MarkdownSegmentsView
          content={content}
          onOpenUrl={onOpenUrl}
          copyLabel={copyLabel}
          copiedLabel={copiedLabel}
        />
      )}
      {streaming ? <span className="sen-chat-stream-cursor" aria-hidden="true" /> : null}
    </div>
  );
});

/**
 * Adaptive 60 fps smooth stream pacer.
 * Runs exclusively inside the leaf message component so ticking never re-renders
 * ChatScreen, the sidebar rail, the composer, or sibling messages.
 */
function useSmoothedStreamText(
  targetText: string,
  active: boolean,
  instantSnap: boolean,
  reducedMotion: boolean,
  onAdvance?: () => void,
): { readonly text: string; readonly catchingUp: boolean } {
  const canAnimate =
    !reducedMotion &&
    !instantSnap &&
    typeof window !== 'undefined' &&
    typeof window.requestAnimationFrame === 'function';

  const [displayedLen, setDisplayedLen] = useState<number>(() =>
    active && canAnimate ? 0 : targetText.length,
  );
  const displayedLenRef = useRef<number>(displayedLen);
  const targetRef = useRef<string>(targetText);
  const prevTargetRef = useRef<string>(targetText);
  const activeRef = useRef<boolean>(active);
  const carryRef = useRef<number>(0);
  const lastFrameMsRef = useRef<number>(0);
  const lastAdvanceNotifyRef = useRef<number>(0);
  const rafIdRef = useRef<number>(0);
  const onAdvanceRef = useRef(onAdvance);
  onAdvanceRef.current = onAdvance;
  activeRef.current = active;
  targetRef.current = targetText;

  useEffect(() => {
    const prevTarget = prevTargetRef.current;
    prevTargetRef.current = targetText;

    if (!canAnimate) {
      if (rafIdRef.current) {
        window.cancelAnimationFrame(rafIdRef.current);
        rafIdRef.current = 0;
      }
      displayedLenRef.current = targetText.length;
      carryRef.current = 0;
      setDisplayedLen(targetText.length);
      return;
    }

    const prefixMismatch =
      displayedLenRef.current > targetText.length ||
      (displayedLenRef.current > 0 &&
        prevTarget.slice(0, displayedLenRef.current) !==
          targetText.slice(0, displayedLenRef.current));

    if (prefixMismatch) {
      displayedLenRef.current = targetText.length;
      carryRef.current = 0;
      setDisplayedLen(targetText.length);
      return;
    }

    if (displayedLenRef.current >= targetText.length) {
      return;
    }

    if (rafIdRef.current) {
      return;
    }

    lastFrameMsRef.current = typeof performance !== 'undefined' ? performance.now() : Date.now();

    const step = (now: number) => {
      rafIdRef.current = 0;
      const target = targetRef.current;
      const current = displayedLenRef.current;
      const backlog = target.length - current;
      if (backlog <= 0) {
        carryRef.current = 0;
        return;
      }

      const rawDt = (now - lastFrameMsRef.current) / 1000;
      lastFrameMsRef.current = now;
      const dt = Math.min(0.064, Math.max(0.004, Number.isFinite(rawDt) ? rawDt : 0.016));

      const charsPerSec = activeRef.current
        ? 32 + backlog * 5.5
        : Math.max(160, backlog * 9.0);

      carryRef.current += charsPerSec * dt;
      const whole = Math.floor(carryRef.current);
      if (whole >= 1) {
        carryRef.current -= whole;
        let nextLen = Math.min(target.length, current + whole);
        if (nextLen > 0 && nextLen < target.length) {
          const code = target.charCodeAt(nextLen - 1);
          if (code >= 0xd800 && code <= 0xdbff) {
            nextLen += 1;
          }
        }
        displayedLenRef.current = nextLen;
        setDisplayedLen(nextLen);
        if (onAdvanceRef.current && now - lastAdvanceNotifyRef.current >= 80) {
          lastAdvanceNotifyRef.current = now;
          onAdvanceRef.current();
        }
      }

      if (displayedLenRef.current < target.length) {
        rafIdRef.current = window.requestAnimationFrame(step);
      } else {
        carryRef.current = 0;
        if (onAdvanceRef.current) {
          onAdvanceRef.current();
        }
      }
    };

    rafIdRef.current = window.requestAnimationFrame(step);
  }, [targetText, active, canAnimate]);

  useEffect(() => {
    return () => {
      if (rafIdRef.current && typeof window !== 'undefined') {
        window.cancelAnimationFrame(rafIdRef.current);
        rafIdRef.current = 0;
      }
    };
  }, []);

  if (!canAnimate || displayedLen >= targetText.length) {
    return { text: targetText, catchingUp: false };
  }
  return {
    text: targetText.slice(0, displayedLen),
    catchingUp: true,
  };
}

interface SmoothedAssistantMarkdownProps {
  readonly content: string;
  readonly isStreaming: boolean;
  readonly instantSnap: boolean;
  readonly onOpenUrl: (url: string) => void;
  readonly copyLabel: string;
  readonly copiedLabel: string;
  readonly onStreamAdvance?: () => void;
}

const SmoothedAssistantMarkdown = memo(function SmoothedAssistantMarkdown({
  content,
  isStreaming,
  instantSnap,
  onOpenUrl,
  copyLabel,
  copiedLabel,
  onStreamAdvance,
}: SmoothedAssistantMarkdownProps) {
  const { reducedMotion } = useMotion();
  const { text, catchingUp } = useSmoothedStreamText(
    content,
    isStreaming,
    instantSnap,
    reducedMotion,
    onStreamAdvance,
  );
  return (
    <MarkdownContent
      content={text}
      onOpenUrl={onOpenUrl}
      copyLabel={copyLabel}
      copiedLabel={copiedLabel}
      streaming={isStreaming || catchingUp}
    />
  );
});

/* ============================================================================
 * Memoized Conversations Rail (272px -> 0px collapsible)
 * ============================================================================ */

interface ConversationsRailProps {
  readonly open: boolean;
  readonly loading?: boolean;
  readonly conversations: readonly NormalizedSummary[];
  readonly activeConvId: string | null;
  readonly channelFilter: ChannelFilter;
  readonly onChangeChannelFilter: (filter: ChannelFilter) => void;
  readonly onToggleRail: () => void;
  readonly locale: SupportedLocale;
  readonly labels: {
    readonly newChat: string;
    readonly searchPlaceholder: string;
    readonly clear: string;
    readonly noResults: string;
    readonly rename: string;
    readonly delete: string;
    readonly cancel: string;
    readonly confirmDelete: string;
    readonly desktopChannel: string;
    readonly telegramChannel: string;
    readonly filterAll: string;
    readonly filterDesktop: string;
    readonly filterTelegram: string;
    readonly collapseSidebar: string;
    readonly expandSidebar: string;
    readonly groupToday: string;
    readonly groupYesterday: string;
    readonly groupPrevious7Days: string;
    readonly groupOlder: string;
  };
  readonly onNewChat: () => void;
  readonly onSelectConversation: (id: string) => void;
  readonly onPrefetchConversation?: (id: string) => void;
  readonly onRenameConversation: (id: string, title: string) => Promise<void>;
  readonly onDeleteConversation: (id: string) => Promise<void>;
}

const RAIL_SKELETON_WIDTHS = ['74%', '58%', '82%', '64%', '70%'] as const;

const ConversationsRailSkeleton = memo(function ConversationsRailSkeleton() {
  return (
    <div className="sen-chat-skel-rail" data-testid="chat-rail-skeleton" aria-busy="true">
      <div className="sen-chat-skel-bar sen-chat-skel-group-label" />
      {RAIL_SKELETON_WIDTHS.map((width, idx) => (
        <div key={idx} className="sen-chat-skel-conv-row">
          <span className="sen-chat-skel-box sen-chat-skel-conv-icon" />
          <div className="sen-chat-skel-conv-lines">
            <span className="sen-chat-skel-bar sen-chat-skel-conv-title" style={{ width }} />
            <span className="sen-chat-skel-bar sen-chat-skel-conv-sub" />
          </div>
        </div>
      ))}
    </div>
  );
});

const ChatThreadSkeleton = memo(function ChatThreadSkeleton() {
  return (
    <div className="sen-chat-skel-thread" data-testid="chat-thread-skeleton" aria-busy="true">
      <div className="sen-chat-skel-turn is-user">
        <div className="sen-chat-skel-bubble" style={{ width: '46%' }} />
      </div>
      <div className="sen-chat-skel-turn is-assistant">
        <span className="sen-chat-skel-box sen-chat-skel-avatar" />
        <div className="sen-chat-skel-assistant-col">
          <span className="sen-chat-skel-bar sen-chat-skel-meta" />
          <span className="sen-chat-skel-bar" style={{ width: '92%' }} />
          <span className="sen-chat-skel-bar" style={{ width: '78%' }} />
          <span className="sen-chat-skel-bar" style={{ width: '56%' }} />
        </div>
      </div>
      <div className="sen-chat-skel-turn is-user">
        <div className="sen-chat-skel-bubble" style={{ width: '34%' }} />
      </div>
      <div className="sen-chat-skel-turn is-assistant">
        <span className="sen-chat-skel-box sen-chat-skel-avatar" />
        <div className="sen-chat-skel-assistant-col">
          <span className="sen-chat-skel-bar sen-chat-skel-meta" />
          <span className="sen-chat-skel-bar" style={{ width: '84%' }} />
          <span className="sen-chat-skel-bar" style={{ width: '62%' }} />
        </div>
      </div>
    </div>
  );
});

const ConversationsRail = memo(function ConversationsRail({
  open,
  loading = false,
  conversations,
  activeConvId,
  channelFilter,
  onChangeChannelFilter,
  onToggleRail,
  locale,
  labels,
  onNewChat,
  onSelectConversation,
  onPrefetchConversation,
  onRenameConversation,
  onDeleteConversation,
}: ConversationsRailProps) {
  const [search, setSearch] = useState('');
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState('');
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  const [collapsedGroups, setCollapsedGroups] = useState<Partial<Record<DateGroupKey, boolean>>>({});

  const grouped = useMemo(() => {
    const q = search.trim().toLowerCase();
    const filtered = conversations.filter((c) => {
      if (channelFilter !== 'all' && c.channel !== channelFilter) return false;
      if (!q) return true;
      return (
        c.title.toLowerCase().includes(q) ||
        c.lastMessagePreview.toLowerCase().includes(q) ||
        (c.peerDisplayName?.toLowerCase().includes(q) ?? false) ||
        (c.peerUsername?.toLowerCase().includes(q) ?? false) ||
        (c.botUsername?.toLowerCase().includes(q) ?? false)
      );
    });

    const sorted = [...filtered].sort((a, b) => b.updatedAtMs - a.updatedAtMs);
    const now = new Date();
    now.setHours(0, 0, 0, 0);
    const todayStartMs = now.getTime();

    const buckets: Record<DateGroupKey, NormalizedSummary[]> = {
      today: [],
      yesterday: [],
      previous7Days: [],
      older: [],
    };
    for (const item of sorted) {
      buckets[resolveDateGroup(item.updatedAtMs, todayStartMs)].push(item);
    }

    const order: readonly { readonly key: DateGroupKey; readonly label: string }[] = [
      { key: 'today', label: labels.groupToday },
      { key: 'yesterday', label: labels.groupYesterday },
      { key: 'previous7Days', label: labels.groupPrevious7Days },
      { key: 'older', label: labels.groupOlder },
    ];
    return order
      .map((entry) => ({ ...entry, items: buckets[entry.key] }))
      .filter((entry) => entry.items.length > 0);
  }, [conversations, search, channelFilter, labels]);

  const submitRename = async (id: string) => {
    const clean = renameDraft.trim();
    setRenamingId(null);
    if (!clean) return;
    await onRenameConversation(id, clean);
  };

  return (
    <aside
      className={['sen-chat-rail', open ? '' : 'is-collapsed'].filter(Boolean).join(' ')}
      data-collapsed={open ? 'false' : 'true'}
      aria-label="Conversations"
      aria-hidden={!open}
    >
      <div className="sen-chat-rail-head">
        <div className="sen-chat-rail-toprow">
          <div className="sen-chat-filter-pills" role="tablist" aria-label="Channel filter">
            {(
              [
                { id: 'all', label: labels.filterAll },
                { id: 'desktop', label: labels.filterDesktop },
                { id: 'telegram', label: labels.filterTelegram },
              ] as const
            ).map((opt) => (
              <button
                key={opt.id}
                type="button"
                role="tab"
                aria-selected={channelFilter === opt.id}
                className={['sen-chat-filter-pill', channelFilter === opt.id ? 'is-active' : '']
                  .filter(Boolean)
                  .join(' ')}
                data-testid={`chat-channel-filter-${opt.id}`}
                onClick={() => {
                  onChangeChannelFilter(opt.id);
                }}
              >
                {opt.label}
              </button>
            ))}
          </div>

          <div className="sen-chat-rail-top-actions">
            <button
              type="button"
              className="sen-chat-rail-icon-btn"
              data-testid="chat-new-btn"
              title={labels.newChat}
              aria-label={labels.newChat}
              onClick={onNewChat}
            >
              <PlusIcon size={15} />
            </button>
            <button
              type="button"
              className="sen-chat-rail-icon-btn"
              aria-label={open ? labels.collapseSidebar : labels.expandSidebar}
              aria-expanded={open}
              title={open ? labels.collapseSidebar : labels.expandSidebar}
              data-testid="chat-rail-toggle"
              onClick={onToggleRail}
            >
              {open ? <ChevronLeftIcon size={15} /> : <ChevronRightIcon size={15} />}
            </button>
          </div>
        </div>

        <div className="sen-chat-search-wrap">
          <span className="sen-chat-search-icon" aria-hidden="true">
            <SearchIcon size={13} />
          </span>
          <input
            type="search"
            className="sen-chat-search-input"
            placeholder={labels.searchPlaceholder}
            aria-label={labels.searchPlaceholder}
            data-testid="chat-search-input"
            value={search}
            onChange={(e) => {
              setSearch(e.target.value);
            }}
          />
          {search ? (
            <button
              type="button"
              className="sen-chat-search-clear"
              aria-label={labels.clear}
              onClick={() => {
                setSearch('');
              }}
            >
              <CloseXIcon size={11} />
            </button>
          ) : null}
        </div>
      </div>

      <div className="sen-chat-rail-list" role="list">
        {loading && conversations.length === 0 ? (
          <ConversationsRailSkeleton />
        ) : grouped.length === 0 ? (
          <div className="sen-chat-rail-empty">{labels.noResults}</div>
        ) : (
          grouped.map((group) => {
            const isGroupCollapsed = Boolean(collapsedGroups[group.key]);
            return (
              <div key={group.key} className="sen-chat-group">
                <button
                  type="button"
                  className="sen-chat-group-toggle"
                  aria-expanded={!isGroupCollapsed}
                  onClick={() => {
                    setCollapsedGroups((prev) => ({
                      ...prev,
                      [group.key]: !prev[group.key],
                    }));
                  }}
                >
                  <ChevronDownIcon
                    size={11}
                    style={{
                      transform: isGroupCollapsed ? 'rotate(-90deg)' : 'rotate(0deg)',
                      transition: 'transform 140ms ease',
                    }}
                  />
                  <span>{group.label}</span>
                  <span className="sen-chat-group-count">{group.items.length}</span>
                </button>
                {!isGroupCollapsed &&
                  group.items.map((conv) => {
                    const isActive = conv.id === activeConvId;
                    const isRenaming = renamingId === conv.id;
                    const isDeleting = confirmDeleteId === conv.id;

                    return (
                      <div
                        key={conv.id}
                        role="listitem"
                        className={['sen-chat-conv-row', isActive ? 'is-active' : '']
                          .filter(Boolean)
                          .join(' ')}
                        data-testid={`chat-conversation-item-${conv.id}`}
                        aria-current={isActive ? 'true' : undefined}
                      >
                        {isRenaming ? (
                          <form
                            className="sen-chat-rename-form"
                            onSubmit={(e) => {
                              e.preventDefault();
                              void submitRename(conv.id);
                            }}
                          >
                            <input
                              type="text"
                              className="sen-chat-rename-input"
                              value={renameDraft}
                              autoFocus
                              onFocus={(e) => {
                                const el = e.currentTarget;
                                el.select();
                                window.requestAnimationFrame(() => {
                                  el.scrollLeft = 0;
                                });
                              }}
                              onChange={(e) => {
                                setRenameDraft(e.target.value);
                              }}
                              onKeyDown={(e) => {
                                if (e.key === 'Escape') {
                                  setRenamingId(null);
                                }
                              }}
                            />
                            <button
                              type="submit"
                              className="sen-chat-icon-btn"
                              aria-label={labels.rename}
                            >
                              <CheckIcon size={13} />
                            </button>
                            <button
                              type="button"
                              className="sen-chat-icon-btn"
                              aria-label={labels.cancel}
                              onClick={() => {
                                setRenamingId(null);
                              }}
                            >
                              <CloseXIcon size={12} />
                            </button>
                          </form>
                        ) : isDeleting ? (
                          <div className="sen-chat-delete-confirm">
                            <span>{labels.confirmDelete}</span>
                            <div style={{ display: 'inline-flex', gap: 4 }}>
                              <Button
                                size="sm"
                                variant="destructive"
                                icon={<TrashIcon size={14} />}
                                data-testid={`chat-delete-confirm-${conv.id}`}
                                onClick={() => {
                                  setConfirmDeleteId(null);
                                  void onDeleteConversation(conv.id);
                                }}
                              >
                                {labels.delete}
                              </Button>
                              <Button
                                size="sm"
                                variant="ghost"
                                icon={<CloseXIcon size={14} />}
                                data-testid={`chat-delete-cancel-${conv.id}`}
                                onClick={() => {
                                  setConfirmDeleteId(null);
                                }}
                              >
                                {labels.cancel}
                              </Button>
                            </div>
                          </div>
                        ) : (
                          <>
                            <button
                              type="button"
                              className="sen-chat-conv-btn"
                              onMouseEnter={() => {
                                onPrefetchConversation?.(conv.id);
                              }}
                              onFocus={() => {
                                onPrefetchConversation?.(conv.id);
                              }}
                              onClick={() => {
                                onSelectConversation(conv.id);
                              }}
                            >
                              {conv.channel === 'telegram' &&
                              (conv.peerDisplayName ||
                                conv.peerUsername ||
                                conv.peerAvatarDataUrl ||
                                conv.botUsername ||
                                conv.botAvatarDataUrl) ? (
                                <TelegramPeerAvatar
                                  name={conv.peerDisplayName ?? conv.title}
                                  username={conv.peerUsername ?? conv.botUsername}
                                  avatarDataUrl={conv.peerAvatarDataUrl ?? conv.botAvatarDataUrl}
                                  botAvatarDataUrl={
                                    conv.peerAvatarDataUrl ? conv.botAvatarDataUrl : null
                                  }
                                  isGroup={conv.peerIsGroup}
                                  size={28}
                                  showTelegramBadge
                                  testId={`chat-conv-peer-avatar-${conv.id}`}
                                />
                              ) : (
                                <span
                                  className={[
                                    'sen-chat-conv-icon',
                                    conv.channel === 'telegram' ? 'is-telegram' : '',
                                  ]
                                    .filter(Boolean)
                                    .join(' ')}
                                  title={
                                    conv.channel === 'telegram'
                                      ? labels.telegramChannel
                                      : labels.desktopChannel
                                  }
                                >
                                  {conv.channel === 'telegram' ? (
                                    <TelegramPaperPlaneIcon size={12} />
                                  ) : (
                                    <ComputerVmIcon size={12} />
                                  )}
                                </span>
                              )}
                              <span className="sen-chat-conv-meta">
                                <span className="sen-chat-conv-title">{conv.title}</span>
                                <span className="sen-chat-conv-sub">
                                  {(() => {
                                    const isRu = locale === 'ru';
                                    if (conv.channel === 'telegram' && conv.botUsername) {
                                      const botSubLabel = conv.peerIsGroup
                                        ? [
                                            isRu ? 'Группа' : 'Group',
                                            conv.peerUsername,
                                            conv.botUsername,
                                          ]
                                            .filter(Boolean)
                                            .join(' · ')
                                        : (() => {
                                            const sameAsTitle =
                                              Boolean(conv.peerDisplayName) &&
                                              conv.peerDisplayName?.trim().toLowerCase() ===
                                                conv.title.trim().toLowerCase();
                                            const senderPart = sameAsTitle
                                              ? conv.peerUsername || null
                                              : [conv.peerDisplayName, conv.peerUsername]
                                                  .filter(Boolean)
                                                  .join(' · ') || null;
                                            return [senderPart, conv.botUsername]
                                              .filter(Boolean)
                                              .join(' · ');
                                          })();
                                      return (
                                        <span
                                          className="sen-chat-conv-sub-peer"
                                          title={botSubLabel}
                                          data-testid={`chat-conv-bot-sub-${conv.id}`}
                                        >
                                          {botSubLabel}
                                        </span>
                                      );
                                    }
                                    if (
                                      conv.channel === 'telegram' &&
                                      (conv.peerDisplayName || conv.peerUsername)
                                    ) {
                                      const sameAsTitle =
                                        Boolean(conv.peerDisplayName) &&
                                        conv.peerDisplayName?.trim().toLowerCase() ===
                                          conv.title.trim().toLowerCase();
                                      const peerSubLabel = sameAsTitle
                                        ? conv.peerUsername || labels.telegramChannel
                                        : [conv.peerDisplayName, conv.peerUsername]
                                            .filter(Boolean)
                                            .join(' · ');
                                      return (
                                        <span
                                          className="sen-chat-conv-sub-peer"
                                          title={peerSubLabel}
                                        >
                                          {peerSubLabel}
                                        </span>
                                      );
                                    }
                                    return (
                                      <span>
                                        {conv.channel === 'telegram'
                                          ? labels.telegramChannel
                                          : labels.desktopChannel}
                                      </span>
                                    );
                                  })()}
                                  <span aria-hidden="true">·</span>
                                  <bdi dir="ltr">{formatRelativeTime(conv.updatedAtMs, locale)}</bdi>
                                </span>
                              </span>
                            </button>

                            <div className="sen-chat-conv-actions">
                              {conv.channel !== 'telegram' ? (
                                <button
                                  type="button"
                                  className="sen-chat-icon-btn"
                                  aria-label={labels.rename}
                                  title={labels.rename}
                                  data-testid={`chat-rename-btn-${conv.id}`}
                                  onClick={() => {
                                    setConfirmDeleteId(null);
                                    setRenameDraft(conv.title);
                                    setRenamingId(conv.id);
                                  }}
                                >
                                  <EditIcon size={14} />
                                </button>
                              ) : null}
                              <button
                                type="button"
                                className="sen-chat-icon-btn is-danger"
                                aria-label={labels.delete}
                                title={labels.delete}
                                data-testid={`chat-delete-btn-${conv.id}`}
                                onClick={() => {
                                  setRenamingId(null);
                                  setConfirmDeleteId(conv.id);
                                }}
                              >
                                <TrashIcon size={14} />
                              </button>
                            </div>
                          </>
                        )}
                      </div>
                    );
                  })}
              </div>
            );
          })
        )}
      </div>
    </aside>
  );
});

/* ============================================================================
 * Minimalist Tool Execution Panel (Unified Collapsible Card)
 * ============================================================================ */

function formatRussianNoun(count: number, one: string, few: string, many: string): string {
  const abs = Math.abs(count);
  const mod100 = abs % 100;
  const mod10 = abs % 10;
  if (mod100 >= 11 && mod100 <= 14) return `${count} ${many}`;
  if (mod10 === 1) return `${count} ${one}`;
  if (mod10 >= 2 && mod10 <= 4) return `${count} ${few}`;
  return `${count} ${many}`;
}

function formatRussianOperations(count: number): string {
  return formatRussianNoun(count, 'операция', 'операции', 'операций');
}

function formatOperationCount(count: number, isRu: boolean): string {
  if (isRu) return formatRussianOperations(count);
  return count === 1 ? '1 operation' : `${count} operations`;
}

function formatToolDuration(
  startedAtMs: number,
  finishedAtMs?: number | null,
  status?: HermesToolInvocationStatus,
  nowMs?: number,
): string | null {
  if (!Number.isFinite(startedAtMs) || startedAtMs <= 0) return null;
  const endMs =
    typeof finishedAtMs === 'number' && Number.isFinite(finishedAtMs) && finishedAtMs >= startedAtMs
      ? finishedAtMs
      : status === 'running' || status === 'awaiting_approval'
        ? (nowMs ?? Date.now())
        : null;
  if (endMs === null) return null;
  const elapsedMs = Math.max(0, endMs - startedAtMs);
  if (elapsedMs < 100 && status === 'completed') return '0.1s';
  if (elapsedMs < 60_000) {
    return `${(elapsedMs / 1000).toFixed(1)}s`;
  }
  const mins = Math.floor(elapsedMs / 60_000);
  const secs = Math.floor((elapsedMs % 60_000) / 1000);
  return `${mins}m ${secs}s`;
}

function formatToolDisplayName(tool: HermesToolInvocation): string {
  if (tool.displayName && tool.displayName.trim().length > 0) {
    return tool.displayName.trim();
  }
  return tool.toolName
    .replace(/^mcp_[a-z0-9-]+_/i, '')
    .replace(/[_-]+/g, ' ')
    .replace(/\b\w/g, (ch) => ch.toUpperCase());
}

function formatToolSubtitle(
  tool: HermesToolInvocation,
  labels: ToolTimelineProps['labels'],
  isRu: boolean,
): string | null {
  const raw = tool.summary?.trim();
  if (raw) {
    const itemsMatch = /^Returned\s+(\d+)\s+items?$/i.exec(raw);
    if (itemsMatch) {
      const count = Number.parseInt(itemsMatch[1] ?? '0', 10);
      return isRu
        ? formatRussianNoun(count, 'элемент', 'элемента', 'элементов')
        : count === 1
          ? '1 item'
          : `${count} items`;
    }
    const resultsMatch = /^Found\s+(\d+)\s+results?$/i.exec(raw);
    if (resultsMatch) {
      const count = Number.parseInt(resultsMatch[1] ?? '0', 10);
      return isRu
        ? formatRussianNoun(count, 'результат', 'результата', 'результатов')
        : count === 1
          ? '1 result'
          : `${count} results`;
    }
    if (isRu) {
      switch (raw.toLowerCase()) {
        case 'message sent':
          return 'Сообщение отправлено';
        case 'message edited':
          return 'Сообщение изменено';
        case 'media downloaded':
          return 'Медиа загружено';
        case 'saved to memory':
          return 'Сохранено в память';
        case 'fetched page':
          return 'Страница загружена';
        case 'search complete':
          return 'Поиск завершён';
        case 'declined by user':
          return 'Отклонено пользователем';
        case 'awaiting approval':
          return 'Ожидает подтверждения';
        case 'approved':
          return 'Подтверждено';
        case 'approval timed out':
          return 'Истекло время подтверждения';
        default:
          break;
      }
    }
    return raw.length > 96 ? `${raw.slice(0, 93)}…` : raw;
  }
  if (tool.status === 'running') return labels.running;
  if (tool.status === 'awaiting_approval') return labels.awaitingApproval;
  if (tool.status === 'error') return labels.error;
  return null;
}

interface ToolIconSpec {
  readonly category: string;
  readonly icon: ReactNode;
}

function resolveToolIconSpec(tool: HermesToolInvocation, hasDiff: boolean): ToolIconSpec {
  const raw = `${tool.toolName} ${tool.displayName}`.toLowerCase();

  if (
    raw.includes('telegram') ||
    raw.includes('botfather') ||
    /(^|[\s:_-])tg[_-]/.test(raw)
  ) {
    return { category: 'telegram', icon: <TelegramPaperPlaneIcon size={13} /> };
  }
  if (
    raw.includes('terminal') ||
    raw.includes('bash') ||
    raw.includes('shell') ||
    raw.includes('run_command') ||
    /(^|[\s:_-])(exec|cmd|sh|process)([\s:_-]|$)/.test(raw)
  ) {
    return { category: 'terminal', icon: <TerminalIcon size={13} /> };
  }
  if (
    hasDiff ||
    raw.includes('edit_file') ||
    raw.includes('write_file') ||
    raw.includes('file_edit') ||
    raw.includes('file_write') ||
    raw.includes('apply_patch') ||
    raw.includes('replace_in_file') ||
    raw.includes('str_replace') ||
    raw.includes('create_file') ||
    raw.includes('modify_file') ||
    /(^|[\s:_-])patch([\s:_-]|$)/.test(raw)
  ) {
    return { category: 'edit', icon: <EditIcon size={13} /> };
  }
  if (
    raw.includes('github') ||
    raw.includes('pull_request') ||
    /(^|[\s:_-])(git|fork|branch|commit)([\s:_-]|$)/.test(raw)
  ) {
    return { category: 'git', icon: <FlowBranchIcon size={13} /> };
  }
  if (
    raw.includes('web_search') ||
    raw.includes('web_fetch') ||
    raw.includes('webfetch') ||
    raw.includes('browser') ||
    raw.includes('playwright') ||
    raw.includes('navigate') ||
    raw.includes('scrape') ||
    /(^|[\s:_-])(http|fetch|url|web)([\s:_-]|$)/.test(raw)
  ) {
    return { category: 'web', icon: <GlobeIcon size={13} /> };
  }
  if (
    raw.includes('memory') ||
    raw.includes('remember') ||
    raw.includes('recall') ||
    raw.includes('knowledge') ||
    raw.includes('compact')
  ) {
    return { category: 'memory', icon: <MemoryBrainIcon size={13} /> };
  }
  if (
    raw.includes('delete') ||
    raw.includes('remove') ||
    raw.includes('unlink') ||
    raw.includes('trash')
  ) {
    return { category: 'delete', icon: <TrashIcon size={13} /> };
  }
  if (
    raw.includes('read_file') ||
    raw.includes('view_file') ||
    raw.includes('file_read') ||
    raw.includes('open_file') ||
    raw.includes('document') ||
    raw.includes('pdf') ||
    raw.includes('docx') ||
    raw.includes('xlsx') ||
    raw.includes('note')
  ) {
    return { category: 'file', icon: <DocumentIcon size={13} /> };
  }
  if (
    raw.includes('list_dir') ||
    raw.includes('list_files') ||
    raw.includes('find_by_name') ||
    raw.includes('workdir') ||
    raw.includes('folder') ||
    raw.includes('directory') ||
    /(^|[\s:_-])(ls|glob|tree)([\s:_-]|$)/.test(raw)
  ) {
    return { category: 'folder', icon: <FolderIcon size={13} /> };
  }
  if (
    raw.includes('grep') ||
    raw.includes('ripgrep') ||
    raw.includes('search') ||
    raw.includes('find')
  ) {
    return { category: 'search', icon: <SearchIcon size={13} /> };
  }
  if (
    raw.includes('schedule') ||
    raw.includes('cron') ||
    raw.includes('calendar') ||
    raw.includes('reminder') ||
    raw.includes('timer')
  ) {
    return { category: 'schedule', icon: <CalendarIcon size={13} /> };
  }
  if (
    raw.includes('screenshot') ||
    raw.includes('image') ||
    raw.includes('vision') ||
    raw.includes('ocr') ||
    /(^|[\s:_-])look([\s:_-]|$)/.test(raw)
  ) {
    return { category: 'vision', icon: <EyeIcon size={13} /> };
  }
  if (
    raw.includes('whisper') ||
    raw.includes('transcribe') ||
    raw.includes('audio') ||
    raw.includes('voice') ||
    raw.includes('speech') ||
    /(^|[\s:_-])tts([\s:_-]|$)/.test(raw)
  ) {
    return { category: 'audio', icon: <WaveformIcon size={13} /> };
  }
  if (
    raw.includes('install') ||
    raw.includes('package') ||
    /(^|[\s:_-])(apt|pip|npm|pnpm|cargo)([\s:_-]|$)/.test(raw)
  ) {
    return { category: 'package', icon: <PackageIcon size={13} /> };
  }
  if (raw.includes('plugin') || raw.includes('widget') || raw.includes('mcp')) {
    return { category: 'plugin', icon: <PluginPuzzleIcon size={13} /> };
  }
  if (
    raw.includes('code') ||
    raw.includes('lint') ||
    raw.includes('build') ||
    raw.includes('compile') ||
    /(^|[\s:_-])test([\s:_-]|$)/.test(raw)
  ) {
    return { category: 'code', icon: <CodeIcon size={13} /> };
  }
  return { category: 'default', icon: <WrenchIcon size={13} /> };
}

const TOOL_PANEL_DEFAULT_VISIBLE = 5;

function finalizeRunningTools(
  tools: readonly HermesToolInvocation[],
  outcome: 'complete' | 'error' | 'cancelled',
  fallbackNowMs: number,
): readonly HermesToolInvocation[] {
  let changed = false;
  const next = tools.map((tool) => {
    if (tool.status !== 'running' && tool.status !== 'awaiting_approval') {
      return tool;
    }
    changed = true;
    const isErr = outcome === 'error';
    return {
      ...tool,
      status: (isErr ? 'error' : 'completed') as HermesToolInvocationStatus,
      finishedAtMs: tool.finishedAtMs ?? Math.max(tool.startedAtMs, fallbackNowMs),
      ...(isErr && !tool.isError ? { isError: true } : {}),
    };
  });
  return changed ? next : tools;
}

interface ToolTimelineProps {
  readonly invocations: readonly HermesToolInvocation[];
  readonly locale?: SupportedLocale;
  readonly labels: {
    readonly dictatorLiberatedMcp: string;
    readonly standardTool: string;
    readonly running: string;
    readonly awaitingApproval: string;
    readonly completed: string;
    readonly error: string;
  };
}

const ToolTimeline = memo(function ToolTimeline({
  invocations,
  locale = 'en',
  labels,
}: ToolTimelineProps) {
  const [collapsed, setCollapsed] = useState(false);
  const [showAll, setShowAll] = useState(false);
  const [expandedRowIds, setExpandedRowIds] = useState<Readonly<Record<string, boolean>>>({});
  const [nowMs, setNowMs] = useState(() => Date.now());

  const hasActive = useMemo(
    () => invocations.some((t) => t.status === 'running' || t.status === 'awaiting_approval'),
    [invocations],
  );
  const hasAwaitingApproval = useMemo(
    () => invocations.some((t) => t.status === 'awaiting_approval'),
    [invocations],
  );
  const hasError = useMemo(
    () => invocations.some((t) => t.status === 'error' || t.isError),
    [invocations],
  );

  useEffect(() => {
    if (!hasActive) return undefined;
    const timer = window.setInterval(() => {
      if (isWindowBackgrounded()) {
        return;
      }
      setNowMs(Date.now());
    }, 250);
    return () => {
      window.clearInterval(timer);
    };
  }, [hasActive]);

  if (invocations.length === 0) return null;

  const isRu = locale === 'ru';
  const totalCount = invocations.length;
  const visibleInvocations =
    showAll || totalCount <= TOOL_PANEL_DEFAULT_VISIBLE
      ? invocations
      : invocations.filter(
          (tool, idx) =>
            idx < TOOL_PANEL_DEFAULT_VISIBLE ||
            tool.status === 'running' ||
            tool.status === 'awaiting_approval',
        );
  const hiddenCount = Math.max(0, totalCount - visibleInvocations.length);

  const beaconState = hasAwaitingApproval
    ? 'is-awaiting'
    : hasActive
      ? 'is-running'
      : hasError
        ? 'is-error'
        : 'is-done';

  const statusLabel = (status: HermesToolInvocationStatus): string => {
    switch (status) {
      case 'running':
        return labels.running;
      case 'awaiting_approval':
        return labels.awaitingApproval;
      case 'error':
        return labels.error;
      case 'completed':
      default:
        return labels.completed;
    }
  };

  const toggleRow = (id: string) => {
    setExpandedRowIds((prev) => ({ ...prev, [id]: !prev[id] }));
  };

  return (
    <div
      className={`sen-tool-exec-panel${collapsed ? ' is-collapsed' : ''}`}
      data-testid="chat-tool-timeline"
    >
      <button
        type="button"
        className="sen-tool-exec-header"
        aria-expanded={!collapsed}
        onClick={() => {
          setCollapsed((c) => !c);
        }}
      >
        <span className={`sen-tool-exec-beacon ${beaconState}`} aria-hidden="true">
          <span className="sen-tool-exec-beacon-dot" />
        </span>
        <span className="sen-tool-exec-title">
          {isRu ? 'Выполнение инструментов' : 'Tool execution'}
        </span>
        <span className={`sen-tool-exec-count ${beaconState}`}>
          {formatOperationCount(totalCount, isRu)}
        </span>
        <span
          className={`sen-tool-exec-chevron${collapsed ? ' is-collapsed' : ''}`}
          aria-hidden="true"
        >
          <svg width="14" height="14" viewBox="0 0 16 16" fill="none">
            <path
              d="M4.25 10L8 6.25L11.75 10"
              stroke="currentColor"
              strokeWidth="1.6"
              strokeLinecap="round"
              strokeLinejoin="round"
            />
          </svg>
        </span>
      </button>

      {!collapsed ? (
        <div className="sen-tool-exec-body">
          {visibleInvocations.map((tool) => {
            const source = classifyToolSource(tool.toolName, tool.source);
            const isDictatorLiberatedMcp = source === 'dictator_liberated_mcp';
            const parsedDiff = tool.summary ? parseGitDiff(tool.summary) : null;
            const isExpanded =
              expandedRowIds[tool.id] !== undefined
                ? Boolean(expandedRowIds[tool.id])
                : Boolean(parsedDiff);
            const duration = formatToolDuration(
              tool.startedAtMs,
              tool.finishedAtMs,
              tool.status,
              nowMs,
            );
            const subtitle = parsedDiff
              ? parsedDiff.filePath ?? (isRu ? 'Изменения в коде' : 'Code changes')
              : formatToolSubtitle(tool, labels, isRu);
            const isErr = tool.status === 'error' || Boolean(tool.isError);
            const rowStatusClass = isErr
              ? 'is-error'
              : tool.status === 'running'
                ? 'is-running'
                : tool.status === 'awaiting_approval'
                  ? 'is-awaiting'
                  : 'is-completed';

            const isActiveRow =
              tool.status === 'running' || tool.status === 'awaiting_approval';
            const toolVisual = resolveToolIconSpec(tool, Boolean(parsedDiff));

            return (
              <div
                key={tool.id}
                className={[
                  'sen-tool-exec-row',
                  rowStatusClass,
                  isDictatorLiberatedMcp ? 'is-dictator-liberated-mcp' : 'is-standard',
                  isActiveRow ? 'is-active' : '',
                  isExpanded ? 'is-expanded' : '',
                ]
                  .filter(Boolean)
                  .join(' ')}
                data-testid={`chat-tool-invocation-${tool.id}`}
                data-tool-source={source}
                data-tool-status={tool.status}
              >
                <button
                  type="button"
                  className="sen-tool-exec-row-trigger"
                  aria-expanded={isExpanded}
                  onClick={() => {
                    toggleRow(tool.id);
                  }}
                >
                  <span
                    className={`sen-tool-exec-status-icon ${rowStatusClass} is-cat-${toolVisual.category}`}
                    data-tool-icon={toolVisual.category}
                    aria-hidden="true"
                  >
                    {tool.status === 'running' ? (
                      <span className="sen-tool-exec-spinner" />
                    ) : (
                      toolVisual.icon
                    )}
                  </span>

                  <span className="sen-tool-exec-row-text">
                    <span className="sen-tool-exec-row-name">{formatToolDisplayName(tool)}</span>
                    {subtitle ? (
                      <span className="sen-tool-exec-row-sub">{subtitle}</span>
                    ) : null}
                  </span>

                  <span className="sen-tool-exec-row-right">
                    {parsedDiff ? (
                      <span className="sen-chat-diff-stats">
                        {parsedDiff.added > 0 ? (
                          <span className="sen-chat-diff-stat-add">+{parsedDiff.added}</span>
                        ) : null}
                        {parsedDiff.removed > 0 ? (
                          <span className="sen-chat-diff-stat-del">-{parsedDiff.removed}</span>
                        ) : null}
                      </span>
                    ) : null}
                    {duration ? <span className="sen-tool-exec-duration">{duration}</span> : null}
                    <span
                      className={`sen-tool-exec-row-chevron${isExpanded ? ' is-open' : ''}`}
                      aria-hidden="true"
                    >
                      <svg width="13" height="13" viewBox="0 0 16 16" fill="none">
                        <path
                          d="M6.25 4.25L10 8L6.25 11.75"
                          stroke="currentColor"
                          strokeWidth="1.6"
                          strokeLinecap="round"
                          strokeLinejoin="round"
                        />
                      </svg>
                    </span>
                  </span>
                </button>

                {isExpanded ? (
                  <div className="sen-tool-exec-detail">
                    <div className="sen-tool-exec-detail-meta">
                      <code className="sen-tool-exec-detail-code">{tool.toolName}</code>
                      <span className="sen-tool-exec-detail-pill">
                        {isDictatorLiberatedMcp ? labels.dictatorLiberatedMcp : labels.standardTool}
                      </span>
                      <span className={`sen-tool-exec-detail-status ${rowStatusClass}`}>
                        {statusLabel(tool.status)}
                      </span>
                    </div>
                    {parsedDiff && tool.summary ? (
                      <GitDiffBlock diff={parsedDiff} rawText={tool.summary} compact />
                    ) : tool.summary ? (
                      <div className="sen-tool-exec-detail-summary">{tool.summary}</div>
                    ) : null}
                  </div>
                ) : null}
              </div>
            );
          })}

          {hiddenCount > 0 || (showAll && totalCount > TOOL_PANEL_DEFAULT_VISIBLE) ? (
            <button
              type="button"
              className="sen-tool-exec-footer-btn"
              onClick={() => {
                setShowAll((s) => !s);
              }}
            >
              <span>
                {showAll
                  ? isRu
                    ? 'Свернуть'
                    : 'Show less'
                  : isRu
                    ? `Показать ещё ${formatRussianOperations(hiddenCount)}`
                    : `Show ${hiddenCount} more ${hiddenCount === 1 ? 'operation' : 'operations'}`}
              </span>
              <svg
                width="13"
                height="13"
                viewBox="0 0 16 16"
                fill="none"
                className={showAll ? 'sen-tool-exec-footer-chev is-up' : 'sen-tool-exec-footer-chev'}
              >
                <path
                  d="M4.25 6.25L8 10L11.75 6.25"
                  stroke="currentColor"
                  strokeWidth="1.6"
                  strokeLinecap="round"
                  strokeLinejoin="round"
                />
              </svg>
            </button>
          ) : null}
        </div>
      ) : null}
    </div>
  );
});

function isStandaloneFileEditTool(tool: HermesToolInvocation): boolean {
  const raw = `${tool.toolName} ${tool.displayName}`.toLowerCase();
  if (
    raw.includes('edit_file') ||
    raw.includes('edit file') ||
    raw.includes('file_edit') ||
    raw.includes('apply_patch') ||
    raw.includes('replace_in_file') ||
    raw.includes('str_replace') ||
    raw.includes('modify_file') ||
    /(^|[\s:_-])patch([\s:_-]|$)/.test(raw)
  ) {
    return true;
  }
  return Boolean(tool.summary && parseGitDiff(tool.summary));
}

interface StandaloneFileEditCardProps {
  readonly tool: HermesToolInvocation;
  readonly locale: SupportedLocale;
  readonly copyLabel: string;
  readonly copiedLabel: string;
}

const StandaloneFileEditCard = memo(function StandaloneFileEditCard({
  tool,
  locale,
  copyLabel,
  copiedLabel,
}: StandaloneFileEditCardProps) {
  const isRu = locale === 'ru';
  const parsedDiff = useMemo(
    () => (tool.summary ? parseGitDiff(tool.summary) : null),
    [tool.summary],
  );
  const isRunning = tool.status === 'running' || tool.status === 'awaiting_approval';
  const isErr = tool.status === 'error' || Boolean(tool.isError);

  if (parsedDiff && tool.summary) {
    return (
      <div
        className="sen-chat-standalone-edit"
        data-testid={`chat-file-edit-${tool.id}`}
        data-tool-status={tool.status}
      >
        <GitDiffBlock
          diff={parsedDiff}
          rawText={tool.summary}
          copyLabel={copyLabel}
          copiedLabel={copiedLabel}
        />
      </div>
    );
  }

  const label = tool.summary?.trim() || formatToolDisplayName(tool);
  return (
    <div
      className={[
        'sen-chat-standalone-edit-fallback',
        isRunning ? 'is-running' : isErr ? 'is-error' : 'is-done',
      ].join(' ')}
      data-testid={`chat-file-edit-${tool.id}`}
      data-tool-status={tool.status}
    >
      <span className="sen-chat-standalone-edit-icon" aria-hidden="true">
        {isRunning ? <span className="sen-tool-exec-spinner" /> : <EditIcon size={13} />}
      </span>
      <span className="sen-chat-standalone-edit-title">{label}</span>
      <span className="sen-chat-standalone-edit-status">
        {isRunning
          ? isRu
            ? 'Изменяю файл…'
            : 'Editing file…'
          : isErr
            ? isRu
              ? 'Ошибка изменения'
              : 'Edit failed'
            : isRu
              ? 'Файл обновлён'
              : 'File updated'}
      </span>
    </div>
  );
});

/* ============================================================================
 * Memoized Message Turn (with always-visible timestamp & attachments)
 * ============================================================================ */

interface CompactionCardProps {
  readonly invocation: HermesToolInvocation;
  readonly locale: SupportedLocale;
}

function formatCompactSummary(
  summary: string | null | undefined,
  isRu: boolean,
): string | null {
  if (!summary) return null;
  const trimmed = summary.trim();
  if (!trimmed) return null;
  if (/^context compacted$/i.test(trimmed)) return null;
  const savedMatch = /^saved\s+([^\s]+)\s+tokens?$/i.exec(trimmed);
  if (savedMatch) {
    const amount = savedMatch[1];
    return isRu ? `сэкономлено ${amount} токенов` : `saved ${amount} tokens`;
  }
  return trimmed;
}

const CompactionCard = memo(function CompactionCard({
  invocation,
  locale,
}: CompactionCardProps) {
  const isRu = locale === 'ru';
  const isActive = invocation.status === 'running' || invocation.status === 'awaiting_approval';
  const isError = invocation.status === 'error' || Boolean(invocation.isError);
  const metaText = formatCompactSummary(invocation.summary, isRu);

  if (isActive) {
    return (
      <div
        className="sen-chat-compact-divider is-active"
        role="status"
        aria-live="polite"
        data-testid="chat-compaction-card"
        data-compact-status="running"
      >
        <span className="sen-chat-compact-divider-line" aria-hidden="true" />
        <span className="sen-chat-compact-divider-body">
          <span className="sen-chat-compact-bars" aria-hidden="true">
            <span className="sen-chat-compact-bar-line is-b1" />
            <span className="sen-chat-compact-bar-line is-b2" />
            <span className="sen-chat-compact-bar-line is-b3" />
            <span className="sen-chat-compact-bar-line is-b4" />
          </span>
          <span className="sen-chat-compact-divider-label">
            {isRu ? 'Сжатие контекста...' : 'Compacting context...'}
          </span>
        </span>
        <span className="sen-chat-compact-divider-line" aria-hidden="true" />
      </div>
    );
  }

  return (
    <div
      className={['sen-chat-compact-divider', isError ? 'is-error' : 'is-done'].join(' ')}
      data-testid="chat-compaction-card"
      data-compact-status={isError ? 'error' : 'completed'}
    >
      <span className="sen-chat-compact-divider-line" aria-hidden="true" />
      <span className="sen-chat-compact-divider-body">
        <span className="sen-chat-compact-done-icon" aria-hidden="true">
          {isError ? <WarningTriangleIcon size={13} /> : <CheckIcon size={13} />}
        </span>
        <span className="sen-chat-compact-divider-label">
          {isError
            ? isRu
              ? 'Не удалось сжать контекст'
              : 'Context compaction failed'
            : isRu
              ? 'Контекст сжат'
              : 'Context compacted'}
        </span>
        {metaText ? (
          <>
            <span className="sen-chat-compact-dot" aria-hidden="true">
              ·
            </span>
            <span className="sen-chat-compact-done-meta">{metaText}</span>
          </>
        ) : null}
      </span>
      <span className="sen-chat-compact-divider-line" aria-hidden="true" />
    </div>
  );
});

interface ThinkingIndicatorProps {
  readonly active: boolean;
  readonly reasoning?: string | null;
  readonly startedAtMs?: number | null;
  readonly durationMs?: number | null;
  readonly locale: SupportedLocale;
}

function formatThinkingSeconds(ms: number, isRu: boolean): string {
  const secs = Math.max(1, Math.round(ms / 1000));
  return isRu ? `${secs}с` : `${secs}s`;
}

const ThinkingIndicator = memo(function ThinkingIndicator({
  active,
  reasoning,
  startedAtMs,
  durationMs,
  locale,
}: ThinkingIndicatorProps) {
  const isRu = locale === 'ru';
  const [expanded, setExpanded] = useState(false);
  const [nowMs, setNowMs] = useState(() => Date.now());
  const trimmedReasoning = reasoning?.trim() ?? '';
  const hasReasoning = trimmedReasoning.length > 0;

  useEffect(() => {
    if (!active) return undefined;
    setNowMs(Date.now());
    const id = window.setInterval(() => {
      if (isWindowBackgrounded()) {
        return;
      }
      setNowMs(Date.now());
    }, 500);
    return () => {
      window.clearInterval(id);
    };
  }, [active]);

  if (active) {
    const elapsedMs = startedAtMs ? Math.max(0, nowMs - startedAtMs) : 0;
    const showElapsed = elapsedMs >= 1000;
    return (
      <div
        className="sen-chat-thinking-card is-active"
        role="status"
        aria-live="polite"
        data-testid="chat-thinking-indicator"
        data-thinking-state="active"
      >
        <button
          type="button"
          className="sen-chat-thinking-pill-btn is-active"
          aria-expanded={hasReasoning ? expanded : undefined}
          onClick={() => {
            if (hasReasoning) {
              setExpanded((prev) => !prev);
            }
          }}
        >
          <span className="sen-chat-thinking-spinner" aria-hidden="true">
            <svg
              className="sen-chat-thinking-spinner-svg"
              width="15"
              height="15"
              viewBox="0 0 16 16"
              fill="none"
            >
              <circle
                cx="8"
                cy="8"
                r="6"
                stroke="currentColor"
                strokeOpacity="0.16"
                strokeWidth="2.1"
              />
              <circle
                cx="8"
                cy="8"
                r="6"
                stroke="#1e7a56"
                strokeWidth="2.1"
                strokeLinecap="round"
                strokeDasharray="17 21"
                strokeDashoffset="4"
              />
              <circle
                cx="8"
                cy="8"
                r="6"
                stroke="#34d399"
                strokeWidth="2.1"
                strokeLinecap="round"
                strokeDasharray="8 30"
                strokeDashoffset="-12"
              />
            </svg>
          </span>
          <span className="sen-chat-thinking-label">
            {isRu ? 'Думает…' : 'Thinking...'}
          </span>
          {showElapsed ? (
            <span className="sen-chat-thinking-elapsed">
              {formatThinkingSeconds(elapsedMs, isRu)}
            </span>
          ) : null}
          <ChevronDownIcon
            size={13}
            className={`sen-chat-thinking-chevron ${expanded && hasReasoning ? 'is-expanded' : ''}`}
          />
        </button>
        {hasReasoning && expanded ? (
          <div className="sen-chat-thinking-body" data-testid="chat-thinking-reasoning">
            {trimmedReasoning}
          </div>
        ) : null}
      </div>
    );
  }

  if (!hasReasoning) return null;

  const doneLabel =
    typeof durationMs === 'number' && durationMs >= 500
      ? isRu
        ? `Думал ${formatThinkingSeconds(durationMs, true)}`
        : `Thought for ${formatThinkingSeconds(durationMs, false)}`
      : isRu
        ? 'Ход мыслей'
        : 'Reasoning';

  return (
    <div
      className="sen-chat-thinking-card is-done"
      data-testid="chat-thinking-indicator"
      data-thinking-state="done"
    >
      <button
        type="button"
        className="sen-chat-thinking-pill-btn"
        aria-expanded={expanded}
        onClick={() => {
          setExpanded((prev) => !prev);
        }}
      >
        <span className="sen-chat-thinking-spinner is-done" aria-hidden="true">
          <svg width="15" height="15" viewBox="0 0 16 16" fill="none">
            <circle
              cx="8"
              cy="8"
              r="6"
              stroke="currentColor"
              strokeOpacity="0.18"
              strokeWidth="2.1"
            />
            <circle
              cx="8"
              cy="8"
              r="6"
              stroke="#34d399"
              strokeOpacity="0.72"
              strokeWidth="2.1"
              strokeLinecap="round"
              strokeDasharray="24 14"
              strokeDashoffset="6"
            />
          </svg>
        </span>
        <span>{doneLabel}</span>
        <ChevronDownIcon
          size={13}
          className={`sen-chat-thinking-chevron ${expanded ? 'is-expanded' : ''}`}
        />
      </button>
      {expanded ? (
        <div className="sen-chat-thinking-body" data-testid="chat-thinking-reasoning">
          {trimmedReasoning}
        </div>
      ) : null}
    </div>
  );
});

interface ConversationPeerInfo {
  readonly isTelegram: boolean;
  readonly isGroup?: boolean;
  readonly displayName?: string | null;
  readonly username?: string | null;
  readonly avatarDataUrl?: string | null;
}

interface MessageTurnProps {
  readonly message: NormalizedMessage;
  readonly locale: SupportedLocale;
  readonly isLatestAssistant: boolean;
  readonly isActivelyStreaming?: boolean;
  readonly conversationPeer?: ConversationPeerInfo;
  readonly copyLabel: string;
  readonly copiedLabel: string;
  readonly regenerateLabel: string;
  readonly retryLabel: string;
  readonly stoppedLabel: string;
  readonly couldNotCompleteLabel: string;
  readonly toolLabels: ToolTimelineProps['labels'];
  readonly onOpenUrl: (url: string) => void;
  readonly onRegenerate?: () => void;
  readonly onStreamAdvance?: () => void;
}

const MessageTurn = memo(function MessageTurn({
  message,
  locale,
  isLatestAssistant,
  isActivelyStreaming,
  conversationPeer,
  copyLabel,
  copiedLabel,
  regenerateLabel,
  retryLabel,
  stoppedLabel,
  couldNotCompleteLabel,
  toolLabels,
  onOpenUrl,
  onRegenerate,
  onStreamAdvance,
}: MessageTurnProps) {
  const [copied, setCopied] = useState(false);
  const copyTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  const handleCopy = () => {
    const clip = typeof navigator !== 'undefined' ? navigator.clipboard : undefined;
    if (clip) {
      void clip.writeText(message.content).catch(() => undefined);
    }
    setCopied(true);
    if (copyTimerRef.current !== null) {
      window.clearTimeout(copyTimerRef.current);
    }
    copyTimerRef.current = window.setTimeout(() => {
      copyTimerRef.current = null;
      setCopied(false);
    }, 1500);
  };

  const formattedTs = useMemo(
    () => formatMessageTimestamp(message.createdAtMs, locale),
    [message.createdAtMs, locale],
  );

  if (message.role === 'user') {
    const hasAttachments = Boolean(message.attachments && message.attachments.length > 0);
    const hasMessageSender = Boolean(
      message.senderName || message.senderUsername || message.senderAvatarDataUrl,
    );
    const useConversationPeerFallback =
      !hasMessageSender &&
      !conversationPeer?.isGroup &&
      message.senderIsExternal !== false &&
      Boolean(
        conversationPeer?.isTelegram &&
          (conversationPeer.displayName ||
            conversationPeer.username ||
            conversationPeer.avatarDataUrl),
      );
    const showExternalSender =
      message.senderIsExternal !== false && (hasMessageSender || useConversationPeerFallback);
    const effectiveSenderName = showExternalSender
      ? (message.senderName ?? (useConversationPeerFallback ? conversationPeer?.displayName : null))
      : null;
    const effectiveSenderUsername = showExternalSender
      ? (message.senderUsername ?? (useConversationPeerFallback ? conversationPeer?.username : null))
      : null;
    const effectiveSenderAvatar = showExternalSender
      ? (message.senderAvatarDataUrl ??
        (!conversationPeer?.isGroup && useConversationPeerFallback
          ? conversationPeer?.avatarDataUrl
          : null))
      : null;

    return (
      <div className="sen-chat-turn sen-chat-turn--user" data-message-id={message.id}>
        {showExternalSender ? (
          <div className="sen-chat-user-sender" data-testid={`chat-msg-sender-${message.id}`}>
            <span className="sen-chat-user-sender-meta">
              {effectiveSenderName ? (
                <span className="sen-chat-user-sender-name">{effectiveSenderName}</span>
              ) : null}
              {effectiveSenderUsername ? (
                <span className="sen-chat-user-sender-handle">{effectiveSenderUsername}</span>
              ) : null}
            </span>
            <TelegramPeerAvatar
              name={effectiveSenderName}
              username={effectiveSenderUsername}
              avatarDataUrl={effectiveSenderAvatar}
              size={22}
              showTelegramBadge
              testId={`chat-msg-sender-avatar-${message.id}`}
            />
          </div>
        ) : null}
        {hasAttachments ? (
          <div className="sen-chat-msg-attachments">
            {message.attachments?.map((att) =>
              att.kind === 'image' && att.previewDataUrl ? (
                <div key={att.id} className="sen-chat-msg-image-card">
                  <img
                    src={att.previewDataUrl}
                    alt={att.name}
                    className="sen-chat-msg-image-thumb"
                  />
                  <span className="sen-chat-msg-image-name">{att.name}</span>
                </div>
              ) : (
                <div key={att.id} className="sen-chat-msg-file-chip">
                  <DocumentIcon size={13} />
                  <span className="sen-chat-msg-file-name">{att.name}</span>
                  <span className="sen-chat-msg-file-size">{formatBytes(att.sizeBytes)}</span>
                </div>
              ),
            )}
          </div>
        ) : null}

        {message.content ? <div className="sen-chat-user-bubble">{message.content}</div> : null}

        <div className="sen-chat-user-footer">
          <div className="sen-chat-turn-actions">
            <button
              type="button"
              className="sen-chat-turn-action-btn"
              data-testid={`chat-msg-copy-${message.id}`}
              onClick={handleCopy}
            >
              {copied ? <CheckIcon size={14} /> : <CopyIcon size={14} />}
              <span>{copied ? copiedLabel : copyLabel}</span>
            </button>
          </div>
          <time
            className="sen-chat-msg-timestamp"
            dateTime={new Date(message.createdAtMs).toISOString()}
            data-testid={`chat-msg-timestamp-${message.id}`}
          >
            {formattedTs}
          </time>
        </div>
      </div>
    );
  }

  const isStreaming =
    isActivelyStreaming !== undefined ? isActivelyStreaming : message.status === 'streaming';
  const allTools = message.toolInvocations ?? [];
  const compactTool = allTools.find((t) => t.toolName === 'context_compact') ?? null;
  const nonCompactTools = compactTool
    ? allTools.filter((t) => t.toolName !== 'context_compact')
    : allTools;
  const fileEditTools = nonCompactTools.filter(isStandaloneFileEditTool);
  const regularTools = nonCompactTools.filter((t) => !isStandaloneFileEditTool(t));
  const hasOtherTools = regularTools.length > 0;
  const hasFileEdits = fileEditTools.length > 0;
  const isCompacting = isStreaming && compactTool?.status === 'running';
  const hasRunningTool =
    regularTools.some((t) => t.status === 'running' || t.status === 'awaiting_approval') ||
    fileEditTools.some((t) => t.status === 'running' || t.status === 'awaiting_approval');
  const hasReasoning = Boolean(message.reasoning && message.reasoning.trim().length > 0);
  const isActivelyThinking = isStreaming && !message.content && !isCompacting && !hasRunningTool;
  const showThinking = isActivelyThinking || hasReasoning;

  const hasAssistantBody =
    Boolean(message.content) ||
    showThinking ||
    hasOtherTools ||
    hasFileEdits ||
    message.status === 'error' ||
    Boolean(message.error) ||
    !compactTool;

  return (
    <div className="sen-chat-turn sen-chat-turn--assistant" data-message-id={message.id}>
      {compactTool ? <CompactionCard invocation={compactTool} locale={locale} /> : null}

      {hasAssistantBody ? (
      <div className="sen-chat-assistant-row">
        <div className="sen-chat-avatar" aria-hidden="true">
          <DictatorLiberatedCrestIcon size={16} />
        </div>
        <div className="sen-chat-assistant-body">
          <div className="sen-chat-assistant-meta">
            <span className="sen-chat-assistant-name">{message.model || 'AI'}</span>
            {message.status === 'cancelled' ? <Badge>{stoppedLabel}</Badge> : null}
            <span className="sen-chat-meta-sep" aria-hidden="true">
              ·
            </span>
            <time
              className="sen-chat-msg-timestamp"
              dateTime={new Date(message.createdAtMs).toISOString()}
              data-testid={`chat-msg-timestamp-${message.id}`}
            >
              {formattedTs}
            </time>
          </div>

          {showThinking ? (
            <ThinkingIndicator
              active={isActivelyThinking || (isStreaming && !message.content && hasReasoning)}
              reasoning={message.reasoning}
              startedAtMs={message.thinkingStartedAtMs}
              durationMs={message.thinkingDurationMs}
              locale={locale}
            />
          ) : null}

          {hasOtherTools ? (
            <ToolTimeline
              invocations={
                isStreaming
                  ? regularTools
                  : finalizeRunningTools(
                      regularTools,
                      message.status === 'error' ? 'error' : 'complete',
                      message.createdAtMs,
                    )
              }
              locale={locale}
              labels={toolLabels}
            />
          ) : null}

          {hasFileEdits
            ? fileEditTools.map((tool) => (
                <StandaloneFileEditCard
                  key={tool.id}
                  tool={tool}
                  locale={locale}
                  copyLabel={copyLabel}
                  copiedLabel={copiedLabel}
                />
              ))
            : null}

          {message.content ? (
            <SmoothedAssistantMarkdown
              content={message.content}
              isStreaming={isStreaming}
              instantSnap={message.status === 'cancelled' || message.status === 'error'}
              onOpenUrl={onOpenUrl}
              copyLabel={copyLabel}
              copiedLabel={copiedLabel}
              onStreamAdvance={onStreamAdvance}
            />
          ) : null}

          {message.status === 'error' || message.error ? (
            <div className="sen-chat-error-box" role="alert">
              <span style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
                <WarningTriangleIcon size={14} />
                <span>{message.error || couldNotCompleteLabel}</span>
              </span>
              {onRegenerate ? (
                <Button size="sm" icon={<RefreshIcon size={14} />} onClick={onRegenerate}>
                  <span>{retryLabel}</span>
                </Button>
              ) : null}
            </div>
          ) : null}

          {!isStreaming ? (
            <div className="sen-chat-turn-actions">
              <button
                type="button"
                className="sen-chat-turn-action-btn"
                data-testid={`chat-msg-copy-${message.id}`}
                onClick={handleCopy}
              >
                {copied ? <CheckIcon size={14} /> : <CopyIcon size={14} />}
                <span>{copied ? copiedLabel : copyLabel}</span>
              </button>
              {isLatestAssistant && onRegenerate ? (
                <button
                  type="button"
                  className="sen-chat-turn-action-btn"
                  data-testid={`chat-msg-regenerate-${message.id}`}
                  onClick={onRegenerate}
                >
                  <RefreshIcon size={14} />
                  <span>{regenerateLabel}</span>
                </button>
              ) : null}
            </div>
          ) : null}
        </div>
      </div>
      ) : null}
    </div>
  );
});

interface DragDropOverlayState {
  readonly active: boolean;
  readonly fileCount: number;
  readonly fileNames: readonly string[];
  readonly hasImages: boolean;
}

const EMPTY_DRAG_OVERLAY: DragDropOverlayState = {
  active: false,
  fileCount: 0,
  fileNames: [],
  hasImages: false,
};

function extractBasename(rawPath: string): string {
  const parts = rawPath.split(/[/\\]/).filter(Boolean);
  return parts[parts.length - 1] ?? rawPath;
}

function isImageFileName(name: string): boolean {
  return /\.(png|jpe?g|webp|gif)$/i.test(name);
}

interface ChatDropOverlayProps {
  readonly state: DragDropOverlayState;
  readonly locale: SupportedLocale;
}

const ChatDropOverlay = memo(function ChatDropOverlay({ state, locale }: ChatDropOverlayProps) {
  const isRu = locale === 'ru';
  const count = state.fileCount;
  const title =
    count > 1
      ? isRu
        ? `Отпустите, чтобы прикрепить (${count})`
        : `Drop ${count} files to attach`
      : isRu
        ? 'Отпустите, чтобы прикрепить'
        : 'Drop files to attach';
  const subtitle = isRu
    ? 'Изображения, код, документы · до 6 файлов'
    : 'Images, code, documents · up to 6 files';
  const overflowCount = Math.max(0, count - state.fileNames.length);

  return (
    <div
      className="sen-chat-drop-overlay"
      data-testid="chat-drop-overlay"
      data-visible={state.active ? 'true' : 'false'}
      aria-hidden={!state.active}
    >
      <div className="sen-chat-drop-frame">
        <svg className="sen-chat-drop-border-svg" aria-hidden="true">
          <rect x="2" y="2" width="calc(100% - 4px)" height="calc(100% - 4px)" rx="18" ry="18" />
        </svg>

        <div className="sen-chat-drop-card">
          <div className="sen-chat-drop-icon-stage" aria-hidden="true">
            <span className="sen-chat-drop-ghost is-left">
              <DocumentIcon size={15} />
            </span>
            <span className="sen-chat-drop-ghost is-right">
              <CodeIcon size={15} />
            </span>
            <span className="sen-chat-drop-icon-main">
              {state.hasImages ? <SparkleIcon size={22} /> : <PlusIcon size={22} />}
            </span>
          </div>

          <div className="sen-chat-drop-title">{title}</div>

          {state.fileNames.length > 0 ? (
            <div className="sen-chat-drop-file-pills">
              {state.fileNames.map((name, idx) => (
                <span key={`${name}-${idx}`} className="sen-chat-drop-file-pill">
                  {name}
                </span>
              ))}
              {overflowCount > 0 ? (
                <span className="sen-chat-drop-file-pill is-more">+{overflowCount}</span>
              ) : null}
            </div>
          ) : (
            <div className="sen-chat-drop-sub">{subtitle}</div>
          )}
        </div>
      </div>
    </div>
  );
});

/* ============================================================================
 * Isolated Bottom Composer + Slash Popover + Attachments + Model/Effort/Context
 * ============================================================================ */

interface ChatComposerProps {
  readonly draftExternal: string | null;
  readonly onConsumeExternalDraft: () => void;
  readonly externalDragging?: boolean;
  readonly pendingExternalFiles?: readonly File[] | null;
  readonly onConsumeExternalFiles?: () => void;
  readonly pendingExternalAttachments?: readonly HermesChatAttachmentInput[] | null;
  readonly onConsumeExternalAttachments?: () => void;
  readonly isStreaming: boolean;
  readonly canSend: boolean;
  readonly inputDeviceId: string;
  readonly activeProviderId: string | null;
  readonly primaryModelId: string;
  readonly reasoningEffort: ReasoningEffort;
  readonly accounts: readonly ProviderAccount[];
  readonly availableModels: readonly ModelDescriptor[];
  readonly conversationUsage: HermesContextUsage | null;
  readonly slashCommands: readonly SlashCommandDescriptor[];
  readonly tr: { readonly t: (key: never, params?: Record<string, string | number>) => string };
  readonly placeholder: string;
  readonly sendLabel: string;
  readonly stopLabel: string;
  readonly dictateLabel: string;
  readonly listeningLabel: string;
  readonly speakingLabel: string;
  readonly onSelectModel: (providerId: string, modelId: string) => void;
  readonly onSelectEffort: (effort: ReasoningEffort) => void | Promise<void>;
  readonly onEnsureModelsLoaded: () => void;
  readonly sharedFolders: readonly VmSharedFolder[];
  readonly vmReady: boolean;
  readonly speechAvailable: boolean;
  readonly activeWorkingDir: string | null;
  readonly hasMessages: boolean;
  readonly locale: SupportedLocale;
  readonly onSelectWorkingDir: (workingDir: string | null) => void;
  readonly onOpenComputer: () => void;
  readonly onSend: (prompt: string, attachments: readonly HermesChatAttachmentInput[]) => void;
  readonly onStop: () => void;
  readonly queuedMessages: readonly HermesQueuedMessage[];
  readonly onRemoveQueued: (queueId: string) => void;
  readonly onClearQueued: () => void;
  readonly onDrainQueued: (queueId?: string) => void;
}

const ChatComposer = memo(function ChatComposer({
  draftExternal,
  onConsumeExternalDraft,
  externalDragging = false,
  pendingExternalFiles = null,
  onConsumeExternalFiles,
  pendingExternalAttachments = null,
  onConsumeExternalAttachments,
  isStreaming,
  canSend,
  inputDeviceId,
  activeProviderId,
  primaryModelId,
  reasoningEffort,
  accounts,
  availableModels,
  conversationUsage,
  slashCommands,
  tr,
  placeholder,
  sendLabel,
  stopLabel,
  dictateLabel,
  listeningLabel,
  speakingLabel,
  onSelectModel,
  onSelectEffort,
  onEnsureModelsLoaded,
  sharedFolders,
  vmReady,
  speechAvailable,
  activeWorkingDir,
  hasMessages,
  locale,
  onSelectWorkingDir,
  onOpenComputer,
  onSend,
  onStop,
  queuedMessages,
  onRemoveQueued,
  onClearQueued,
  onDrainQueued,
}: ChatComposerProps) {
  const { bridge, pushToast } = useBridge();
  const [draft, setDraft] = useState('');
  const [attachments, setAttachments] = useState<readonly HermesChatAttachmentInput[]>([]);
  const initialVoicePreview = useMemo(() => {
    if (typeof window === 'undefined' || typeof window.location?.search !== 'string') return null;
    const v = new URLSearchParams(window.location.search).get('chatVoice');
    return v === 'listening' || v === 'transcribing' ? v : null;
  }, []);
  const [isDragging, setIsDragging] = useState(false);
  const [isDictating, setIsDictating] = useState(initialVoicePreview === 'listening');
  const [isTranscribing, setIsTranscribing] = useState(initialVoicePreview === 'transcribing');
  const [liveCommitted, setLiveCommitted] = useState(
    initialVoicePreview === 'transcribing'
      ? locale === 'ru'
        ? 'Проверяю статус виртуального компьютера…'
        : 'Checking virtual computer status…'
      : '',
  );
  const [liveVolatile, setLiveVolatile] = useState('');
  const [dictationNotice, setDictationNotice] = useState<string | null>(null);
  const [slashDismissed, setSlashDismissed] = useState(false);
  const [slashActiveIdx, setSlashActiveIdx] = useState(0);
  const [modelMenuOpen, setModelMenuOpen] = useState(false);
  const [effortMenuOpen, setEffortMenuOpen] = useState(false);
  const [workdirMenuOpen, setWorkdirMenuOpen] = useState(false);
  const [effortDragRatio, setEffortDragRatio] = useState<number | null>(null);
  const [pendingEffort, setPendingEffort] = useState<ReasoningEffort | null>(null);

  const textareaRef = useRef<HTMLTextAreaElement | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const composerCardRef = useRef<HTMLDivElement | null>(null);
  const effortAnchorRef = useRef<HTMLDivElement | null>(null);
  const workdirAnchorRef = useRef<HTMLDivElement | null>(null);
  const effortTrackRef = useRef<HTMLDivElement | null>(null);
  const effortDragCleanupRef = useRef<(() => void) | null>(null);
  const suppressStopClickRef = useRef(false);
  const suppressStopTimerRef = useRef<number | null>(null);
  const isDictatingRef = useRef(false);
  isDictatingRef.current = isDictating;

  useEffect(() => {
    return () => {
      if (suppressStopTimerRef.current !== null) {
        window.clearTimeout(suppressStopTimerRef.current);
      }
    };
  }, []);

  useEffect(() => {
    if (draftExternal !== null) {
      setDraft(draftExternal);
      setSlashDismissed(false);
      onConsumeExternalDraft();
      window.requestAnimationFrame(() => {
        textareaRef.current?.focus();
      });
    }
  }, [draftExternal, onConsumeExternalDraft]);

  useEffect(() => {
    const el = textareaRef.current;
    if (!el) return;
    el.style.height = 'auto';
    const nextHeight = Math.min(180, Math.max(28, el.scrollHeight));
    el.style.height = `${nextHeight}px`;
    el.style.overflowY = el.scrollHeight > 180 ? 'auto' : 'hidden';
  }, [draft]);

  useEffect(() => {
    return () => {
      if (isDictatingRef.current && bridge.stopLiveDictation) {
        void bridge.stopLiveDictation(false).catch(() => undefined);
      }
    };
  }, [bridge]);

  useEffect(() => {
    if (!isDictating) return undefined;
    const handleEscapeCancel = (e: globalThis.KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      e.preventDefault();
      e.stopPropagation();
      setIsDictating(false);
      setIsTranscribing(false);
      setDictationNotice(null);
      if (bridge.cancelLiveDictation) {
        void bridge.cancelLiveDictation().catch(() => undefined);
      } else if (bridge.stopLiveDictation) {
        void bridge.stopLiveDictation(false).catch(() => undefined);
      }
    };
    window.addEventListener('keydown', handleEscapeCancel, true);
    return () => {
      window.removeEventListener('keydown', handleEscapeCancel, true);
    };
  }, [isDictating, bridge]);

  // Subscribe to live transcript updates while dictating or transcribing (NORM-663)
  useEffect(() => {
    if (!isDictating && !isTranscribing) return undefined;
    const unsubLive = bridge.subscribe('dictator-liberated://live-transcript', (evt) => {
      if (evt.committedText || evt.volatileText) {
        setLiveCommitted(evt.committedText);
        setLiveVolatile(evt.volatileText);
      }
    });
    const unsubHud = bridge.subscribe('dictation://hud-state', (evt) => {
      if (evt.committedText || evt.volatileText) {
        setLiveCommitted(evt.committedText);
        setLiveVolatile(evt.volatileText);
      }
    });
    return () => {
      unsubLive();
      unsubHud();
    };
  }, [isDictating, isTranscribing, bridge]);

  // Subscribe to unfocused composer draft injection (NORM-667)
  useEffect(() => {
    const unsub = bridge.subscribe('dictator-liberated://chat-insert-draft', (evt) => {
      const incoming = evt.text.trim();
      if (!incoming) return;
      setDraft((prev) => {
        const trimmedEnd = prev.replace(/\s+$/, '');
        return trimmedEnd ? `${trimmedEnd} ${incoming}` : incoming;
      });
      if (evt.focus) {
        window.requestAnimationFrame(() => {
          textareaRef.current?.focus();
        });
      }
    });
    return () => {
      unsub();
    };
  }, [bridge]);

  useEffect(() => {
    return () => {
      effortDragCleanupRef.current?.();
      effortDragCleanupRef.current = null;
    };
  }, []);

  useEffect(() => {
    if (!effortMenuOpen) {
      setEffortDragRatio(null);
    }
  }, [effortMenuOpen]);

  useEffect(() => {
    if (!modelMenuOpen && !effortMenuOpen && !workdirMenuOpen) return undefined;
    const handleDocDown = (e: MouseEvent) => {
      const target = e.target as Node | null;
      if (!target) return;
      if (composerCardRef.current && !composerCardRef.current.contains(target)) {
        setModelMenuOpen(false);
        setEffortMenuOpen(false);
        setWorkdirMenuOpen(false);
        return;
      }
      if (effortMenuOpen && effortAnchorRef.current && !effortAnchorRef.current.contains(target)) {
        setEffortMenuOpen(false);
      }
      if (workdirMenuOpen && workdirAnchorRef.current && !workdirAnchorRef.current.contains(target)) {
        setWorkdirMenuOpen(false);
      }
    };
    const handleDocKeyDown = (e: globalThis.KeyboardEvent) => {
      if (e.key === 'Escape') {
        setModelMenuOpen(false);
        setEffortMenuOpen(false);
        setWorkdirMenuOpen(false);
      }
    };
    document.addEventListener('mousedown', handleDocDown);
    document.addEventListener('keydown', handleDocKeyDown);
    return () => {
      document.removeEventListener('mousedown', handleDocDown);
      document.removeEventListener('keydown', handleDocKeyDown);
    };
  }, [modelMenuOpen, effortMenuOpen, workdirMenuOpen]);

  // Rich Slash Suggestions Popover matching /^\/[^\s]*$/
  const slashQuery = useMemo(() => {
    const match = /^\/([^\s]*)$/.exec(draft);
    return match ? (match[1] ?? '').toLowerCase() : null;
  }, [draft]);

  const filteredSlashCommands = useMemo(() => {
    if (slashQuery === null) return [];
    if (!slashQuery) return slashCommands;
    const prefixMatches: SlashCommandDescriptor[] = [];
    const fuzzyMatches: SlashCommandDescriptor[] = [];
    for (const cmd of slashCommands) {
      const nameLower = cmd.command.toLowerCase();
      const descLower = cmd.description.toLowerCase();
      if (nameLower.startsWith(slashQuery)) {
        prefixMatches.push(cmd);
      } else if (nameLower.includes(slashQuery) || descLower.includes(slashQuery)) {
        fuzzyMatches.push(cmd);
      }
    }
    return [...prefixMatches, ...fuzzyMatches];
  }, [slashCommands, slashQuery]);

  const slashPopoverOpen = slashQuery !== null && !slashDismissed;

  useEffect(() => {
    setSlashActiveIdx(0);
  }, [slashQuery]);

  const applySlashSuggestion = useCallback(
    (cmd: SlashCommandDescriptor) => {
      const hint = normalizeSlashUsageHint(cmd.command, cmd.usageHint);
      const inserted = `/${cmd.command}${hint ? ' ' : ''}`;
      setDraft(inserted);
      setSlashDismissed(true);
      window.requestAnimationFrame(() => {
        const el = textareaRef.current;
        if (el) {
          el.focus();
          el.setSelectionRange(inserted.length, inserted.length);
        }
      });
    },
    [],
  );

  // Connected providers & grouped models
  const connectedAccounts = useMemo(
    () => accounts.filter((a) => a.connected || a.id === activeProviderId),
    [accounts, activeProviderId],
  );

  const groupedModels = useMemo(() => {
    const byProvider = new Map<string, { account: ProviderAccount | null; models: ModelDescriptor[] }>();
    for (const acc of connectedAccounts) {
      byProvider.set(acc.id, { account: acc, models: [] });
    }
    for (const model of availableModels) {
      const existing = byProvider.get(model.providerId);
      if (existing) {
        existing.models.push(model);
      } else {
        const matchedAcc = accounts.find((a) => a.id === model.providerId) ?? null;
        if (matchedAcc?.connected || model.providerId === activeProviderId) {
          byProvider.set(model.providerId, { account: matchedAcc, models: [model] });
        }
      }
    }
    return Array.from(byProvider.entries())
      .map(([providerId, entry]) => ({
        providerId,
        label: entry.account?.displayName ?? entry.models[0]?.providerLabel ?? providerId,
        account: entry.account,
        models: entry.models,
      }))
      .filter((g) => g.models.length > 0);
  }, [connectedAccounts, availableModels, accounts, activeProviderId]);

  const activeModelDescriptor = useMemo(
    () =>
      availableModels.find(
        (m) =>
          m.id === primaryModelId &&
          (!activeProviderId || m.providerId === activeProviderId),
      ) ??
      availableModels.find((m) => m.id === primaryModelId) ??
      null,
    [availableModels, primaryModelId, activeProviderId],
  );

  const activeAccount = useMemo(() => {
    const targetPid = activeModelDescriptor?.providerId ?? activeProviderId;
    return accounts.find((a) => a.id === targetPid) ?? null;
  }, [accounts, activeModelDescriptor?.providerId, activeProviderId]);

  const providerRoutingLabel = useMemo(
    () => formatProviderRoutingText(primaryModelId, activeAccount, activeProviderId),
    [primaryModelId, activeAccount, activeProviderId],
  );

  const availableEfforts: readonly ReasoningEffort[] = useMemo(() => {
    if (activeModelDescriptor?.supportedEfforts && activeModelDescriptor.supportedEfforts.length > 0) {
      return activeModelDescriptor.supportedEfforts;
    }
    return ['none', 'low', 'medium', 'high', 'max'];
  }, [activeModelDescriptor]);

  useEffect(() => {
    setPendingEffort(null);
  }, [reasoningEffort]);

  const effectiveEffort = pendingEffort ?? reasoningEffort;
  const effortCount = availableEfforts.length;
  const selectedEffortIdx = Math.max(0, availableEfforts.indexOf(effectiveEffort));
  const committedEffortRatio = effortCount > 1 ? selectedEffortIdx / (effortCount - 1) : 1;
  const displayEffortRatio = effortDragRatio !== null ? effortDragRatio : committedEffortRatio;
  const previewEffortIdx =
    effortCount > 1
      ? Math.min(effortCount - 1, Math.max(0, Math.round(displayEffortRatio * (effortCount - 1))))
      : 0;
  const previewEffort = availableEfforts[previewEffortIdx] ?? effectiveEffort;
  const previewTier = getEffortTier(previewEffort);
  const activeTier = getEffortTier(effectiveEffort);

  const commitEffort = useCallback(
    (nextEff: ReasoningEffort) => {
      setPendingEffort(nextEff);
      const res = onSelectEffort(nextEff);
      if (res && typeof res.catch === 'function') {
        void res.catch(() => {
          setPendingEffort((cur) => (cur === nextEff ? null : cur));
        });
      }
    },
    [onSelectEffort],
  );

  const computeEffortTrackRatio = useCallback((clientX: number): number => {
    const track = effortTrackRef.current;
    if (!track) return 0;
    const rect = track.getBoundingClientRect();
    const inset = 11;
    const span = Math.max(1, rect.width - inset * 2);
    return Math.min(1, Math.max(0, (clientX - rect.left - inset) / span));
  }, []);

  const handleEffortTrackPointerDown = useCallback(
    (e: React.PointerEvent<HTMLDivElement>) => {
      if (e.button !== 0 || effortCount === 0) return;
      e.preventDefault();
      const trackEl = e.currentTarget;
      const pointerId = e.pointerId;
      try {
        if (typeof trackEl.setPointerCapture === 'function') {
          trackEl.setPointerCapture(pointerId);
        }
      } catch {
        // Ignore capture failure on synthetic test events
      }
      const startX = e.clientX;
      let lastRatio = computeEffortTrackRatio(e.clientX);
      let dragged = false;

      effortDragCleanupRef.current?.();

      const handleMove = (ev: PointerEvent) => {
        if (!dragged && Math.abs(ev.clientX - startX) <= 3) return;
        dragged = true;
        lastRatio = computeEffortTrackRatio(ev.clientX);
        setEffortDragRatio(lastRatio);
      };

      const releaseCapture = () => {
        try {
          if (typeof trackEl.hasPointerCapture === 'function' && trackEl.hasPointerCapture(pointerId)) {
            trackEl.releasePointerCapture(pointerId);
          }
        } catch {
          // Ignore release failure
        }
      };

      const finish = (ev: PointerEvent) => {
        cleanup();
        releaseCapture();
        const ratio = dragged ? lastRatio : computeEffortTrackRatio(ev.clientX);
        const idx =
          effortCount > 1
            ? Math.min(effortCount - 1, Math.max(0, Math.round(ratio * (effortCount - 1))))
            : 0;
        const nextEff = availableEfforts[idx];
        suppressStopClickRef.current = true;
        if (suppressStopTimerRef.current !== null) {
          window.clearTimeout(suppressStopTimerRef.current);
        }
        suppressStopTimerRef.current = window.setTimeout(() => {
          suppressStopTimerRef.current = null;
          suppressStopClickRef.current = false;
        }, 120);
        setEffortDragRatio(null);
        if (nextEff && nextEff !== effectiveEffort) {
          commitEffort(nextEff);
        }
      };

      const cancel = () => {
        cleanup();
        releaseCapture();
        setEffortDragRatio(null);
      };

      const cleanup = () => {
        window.removeEventListener('pointermove', handleMove);
        window.removeEventListener('pointerup', finish);
        window.removeEventListener('pointercancel', cancel);
        if (effortDragCleanupRef.current === cleanup) {
          effortDragCleanupRef.current = null;
        }
      };

      effortDragCleanupRef.current = cleanup;
      window.addEventListener('pointermove', handleMove);
      window.addEventListener('pointerup', finish);
      window.addEventListener('pointercancel', cancel);
    },
    [availableEfforts, commitEffort, computeEffortTrackRatio, effectiveEffort, effortCount],
  );

  const handleEffortSliderKeyDown = useCallback(
    (e: React.KeyboardEvent<HTMLDivElement>) => {
      if (effortCount === 0) return;
      if (e.key === 'ArrowLeft' || e.key === 'ArrowDown') {
        e.preventDefault();
        const nextIdx = Math.max(0, selectedEffortIdx - 1);
        const nextEff = availableEfforts[nextIdx];
        if (nextEff) commitEffort(nextEff);
      } else if (e.key === 'ArrowRight' || e.key === 'ArrowUp') {
        e.preventDefault();
        const nextIdx = Math.min(effortCount - 1, selectedEffortIdx + 1);
        const nextEff = availableEfforts[nextIdx];
        if (nextEff) commitEffort(nextEff);
      } else if (e.key === 'Home') {
        e.preventDefault();
        const nextEff = availableEfforts[0];
        if (nextEff) commitEffort(nextEff);
      } else if (e.key === 'End') {
        e.preventDefault();
        const nextEff = availableEfforts[effortCount - 1];
        if (nextEff) commitEffort(nextEff);
      } else if (e.key === 'Escape') {
        e.preventDefault();
        setEffortMenuOpen(false);
      }
    },
    [availableEfforts, commitEffort, effortCount, selectedEffortIdx],
  );

  // Context Token Meter — strictly uses real Hermes reported usage (no client-side draft guessing)
  const contextMeter = useMemo(() => {
    const contextWindow =
      conversationUsage?.contextWindow ??
      activeModelDescriptor?.contextWindow ??
      128_000;
    const usedTokens = Math.min(contextWindow, Math.max(0, conversationUsage?.usedTokens ?? 0));
    const remainingTokens =
      conversationUsage?.remainingTokens !== undefined
        ? Math.max(0, conversationUsage.remainingTokens)
        : Math.max(0, contextWindow - usedTokens);
    const ratio = contextWindow > 0 ? Math.min(1, usedTokens / contextWindow) : 0;
    const estimated = Boolean(conversationUsage?.estimated);
    return { usedTokens, remainingTokens, contextWindow, ratio, estimated };
  }, [activeModelDescriptor?.contextWindow, conversationUsage]);

  const appendAttachments = useCallback(
    (incoming: readonly HermesChatAttachmentInput[]) => {
      if (incoming.length === 0) return;
      setAttachments((prev) => {
        const nextList = [...prev];
        let imageCount = nextList.filter((a) => a.kind === 'image').length;
        for (const item of incoming) {
          const isImage = item.kind === 'image';
          if (nextList.length >= MAX_ATTACH_FILES) {
            pushToast({
              id: `att-max-files-${Date.now()}`,
              text: tFallback(tr, 'chat.attach.tooManyFiles', 'Maximum 6 files per message.'),
              tone: 'warning',
            });
            break;
          }
          if (isImage && imageCount >= MAX_ATTACH_IMAGES) {
            pushToast({
              id: `att-max-imgs-${Date.now()}`,
              text: tFallback(tr, 'chat.attach.tooManyImages', 'Maximum 4 images per message.'),
              tone: 'warning',
            });
            continue;
          }
          if (isImage && item.sizeBytes > MAX_IMAGE_BYTES) {
            pushToast({
              id: `att-img-size-${Date.now()}`,
              text: tFallback(tr, 'chat.attach.imageTooLarge', 'Image exceeds the 20 MB limit.'),
              tone: 'warning',
            });
            continue;
          }
          if (!isImage && item.sizeBytes > MAX_FILE_BYTES) {
            pushToast({
              id: `att-file-size-${Date.now()}`,
              text: tFallback(tr, 'chat.attach.fileTooLarge', 'File exceeds the 40 MB limit.'),
              tone: 'warning',
            });
            continue;
          }
          nextList.push(item);
          if (isImage) imageCount += 1;
        }
        return nextList;
      });
      window.requestAnimationFrame(() => {
        textareaRef.current?.focus();
      });
    },
    [pushToast, tr],
  );

  const addFiles = useCallback(
    async (files: FileList | readonly File[]) => {
      const incoming = Array.from(files);
      if (incoming.length === 0) return;

      const nextList = [...attachments];
      let imageCount = nextList.filter((a) => a.kind === 'image').length;

      for (const file of incoming) {
        const isImage = file.type.startsWith('image/');
        if (nextList.length >= MAX_ATTACH_FILES) {
          pushToast({
            id: `att-max-files-${Date.now()}`,
            text: tFallback(tr, 'chat.attach.tooManyFiles', 'Maximum 6 files per message.'),
            tone: 'warning',
          });
          break;
        }
        if (isImage && imageCount >= MAX_ATTACH_IMAGES) {
          pushToast({
            id: `att-max-imgs-${Date.now()}`,
            text: tFallback(tr, 'chat.attach.tooManyImages', 'Maximum 4 images per message.'),
            tone: 'warning',
          });
          continue;
        }
        if (isImage && file.size > MAX_IMAGE_BYTES) {
          pushToast({
            id: `att-img-size-${Date.now()}`,
            text: tFallback(tr, 'chat.attach.imageTooLarge', 'Image exceeds the 20 MB limit.'),
            tone: 'warning',
          });
          continue;
        }
        if (!isImage && file.size > MAX_FILE_BYTES) {
          pushToast({
            id: `att-file-size-${Date.now()}`,
            text: tFallback(tr, 'chat.attach.fileTooLarge', 'File exceeds the 40 MB limit.'),
            tone: 'warning',
          });
          continue;
        }
        try {
          const parsed = await readFileAsAttachment(file);
          nextList.push(parsed);
          if (isImage) imageCount += 1;
        } catch (err: unknown) {
          pushToast({
            id: `att-read-err-${Date.now()}`,
            text: err instanceof Error ? err.message : String(err),
            tone: 'error',
          });
        }
      }
      setAttachments(nextList);
    },
    [attachments, pushToast, tr],
  );

  useEffect(() => {
    if (pendingExternalFiles && pendingExternalFiles.length > 0) {
      void addFiles(pendingExternalFiles);
      onConsumeExternalFiles?.();
    }
  }, [pendingExternalFiles, addFiles, onConsumeExternalFiles]);

  useEffect(() => {
    if (pendingExternalAttachments && pendingExternalAttachments.length > 0) {
      appendAttachments(pendingExternalAttachments);
      onConsumeExternalAttachments?.();
    }
  }, [pendingExternalAttachments, appendAttachments, onConsumeExternalAttachments]);

  const handleFileChange = (e: ChangeEvent<HTMLInputElement>) => {
    if (e.target.files && e.target.files.length > 0) {
      void addFiles(e.target.files);
      e.target.value = '';
    }
  };

  const handlePaste = (e: ClipboardEvent<HTMLTextAreaElement>) => {
    const files = e.clipboardData.files;
    if (files.length > 0) {
      e.preventDefault();
      void addFiles(files);
    }
  };

  const handleDragOver = (e: DragEvent<HTMLDivElement>) => {
    if (e.dataTransfer.types.includes('Files')) {
      e.preventDefault();
      if (!isDragging) setIsDragging(true);
    }
  };

  const handleDragLeave = (e: DragEvent<HTMLDivElement>) => {
    if (composerCardRef.current && !composerCardRef.current.contains(e.relatedTarget as Node | null)) {
      setIsDragging(false);
    }
  };

  const handleDrop = (e: DragEvent<HTMLDivElement>) => {
    if (e.dataTransfer.files.length > 0) {
      e.preventDefault();
      e.stopPropagation();
      setIsDragging(false);
      void addFiles(e.dataTransfer.files);
    } else {
      setIsDragging(false);
    }
  };

  const subscribeMicLevel = useCallback(
    (handler: (sample: MicLevelSample) => void) => {
      if (!bridge.onMicLevel) {
        return () => undefined;
      }
      return bridge.onMicLevel(handler);
    },
    [bridge],
  );

  const handleSubmit = () => {
    const clean = draft.trim();
    if (!clean && attachments.length === 0) return;
    if (!canSend && (isStreaming || !clean.startsWith('/'))) return;
    const currentAttachments = attachments;
    onSend(clean, currentAttachments);
    if (canSend || (!isStreaming && clean.startsWith('/'))) {
      setDraft('');
      setAttachments([]);
      setSlashDismissed(false);
    }
  };

  const handleKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (slashPopoverOpen && filteredSlashCommands.length > 0) {
      if (e.key === 'ArrowDown') {
        e.preventDefault();
        setSlashActiveIdx((prev) => (prev + 1) % filteredSlashCommands.length);
        return;
      }
      if (e.key === 'ArrowUp') {
        e.preventDefault();
        setSlashActiveIdx(
          (prev) => (prev - 1 + filteredSlashCommands.length) % filteredSlashCommands.length,
        );
        return;
      }
      if (e.key === 'Escape') {
        e.preventDefault();
        setSlashDismissed(true);
        return;
      }
      if (e.key === 'Tab') {
        e.preventDefault();
        const selected = filteredSlashCommands[slashActiveIdx] ?? filteredSlashCommands[0];
        if (selected) applySlashSuggestion(selected);
        return;
      }
      if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
        const selected = filteredSlashCommands[slashActiveIdx] ?? filteredSlashCommands[0];
        if (selected && draft.trim() !== `/${selected.command}`) {
          e.preventDefault();
          applySlashSuggestion(selected);
          return;
        }
      }
    } else if (slashPopoverOpen && e.key === 'Escape') {
      e.preventDefault();
      setSlashDismissed(true);
      return;
    }

    if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      handleSubmit();
    }
  };

  const handleToggleDictation = () => {
    if (isDictating) {
      setIsDictating(false);
      setIsTranscribing(true);
      if (!bridge.stopLiveDictation) {
        setIsTranscribing(false);
        return;
      }
      void bridge
        .stopLiveDictation(false)
        .then((res) => {
          const text = res.transcript?.trim();
          if (text) {
            setDictationNotice(null);
            setDraft((prev) => {
              const trimmedEnd = prev.replace(/\s+$/, '');
              return trimmedEnd ? `${trimmedEnd} ${text}` : text;
            });
            window.requestAnimationFrame(() => {
              textareaRef.current?.focus();
            });
          } else if (res.statusMessage) {
            setDictationNotice(res.statusMessage);
          }
        })
        .catch((err: unknown) => {
          const msg = err instanceof Error ? err.message : String(err);
          setDictationNotice(msg);
          pushToast({
            id: `chat-mic-err-${Date.now()}`,
            text: msg,
            tone: 'error',
          });
        })
        .finally(() => {
          setIsTranscribing(false);
          setLiveCommitted('');
          setLiveVolatile('');
        });
      return;
    }

    if (!speechAvailable) {
      pushToast({
        id: `chat-mic-gated-${Date.now()}`,
        text: tFallback(
          tr,
          'chat.voice.unavailableTooltip',
          'Voice input requires Virtual Computer + Whisper',
        ),
        tone: 'warning',
      });
      return;
    }

    if (!bridge.startLiveDictation) {
      pushToast({
        id: `chat-mic-unavail-${Date.now()}`,
        text: tFallback(
          tr,
          'chat.voice.unavailableTooltip',
          'Voice input requires Virtual Computer + Whisper',
        ),
        tone: 'info',
      });
      return;
    }

    setDictationNotice(null);
    setLiveCommitted('');
    setLiveVolatile('');
    setIsDictating(true);
    void bridge.startLiveDictation(inputDeviceId || null, false, true).catch((err: unknown) => {
      setIsDictating(false);
      const msg = err instanceof Error ? err.message : String(err);
      setDictationNotice(msg);
      pushToast({
        id: `chat-mic-start-err-${Date.now()}`,
        text: msg,
        tone: 'error',
      });
    });
  };

  const radius = 7;
  const circumference = 2 * Math.PI * radius;
  const dashOffset = circumference * (1 - contextMeter.ratio);
  const canSubmit =
    (draft.trim().length > 0 || attachments.length > 0) &&
    (canSend || (!isStreaming && draft.trim().startsWith('/')));
  const isRuComposer = locale === 'ru';
  const queueSendLabel = isRuComposer ? 'Добавить в очередь' : 'Add to queue';

  return (
    <div className="sen-chat-composer-wrap">
      {queuedMessages.length > 0 ? (
        <div
          className="sen-chat-queue-dock"
          data-testid="chat-queue-dock"
          aria-label={isRuComposer ? 'Очередь сообщений' : 'Queued messages'}
        >
          <div className="sen-chat-queue-head">
            <div className="sen-chat-queue-head-left">
              <span className="sen-chat-queue-badge">
                {isRuComposer
                  ? `В очереди · ${queuedMessages.length}`
                  : `Queued · ${queuedMessages.length}`}
              </span>
              <span className="sen-chat-queue-status">
                {isStreaming
                  ? isRuComposer
                    ? 'Отправится следом'
                    : 'Runs next'
                  : isRuComposer
                    ? 'На паузе'
                    : 'Paused'}
              </span>
            </div>
            <div className="sen-chat-queue-head-actions">
              {!isStreaming && canSend ? (
                <button
                  type="button"
                  className="sen-chat-queue-text-btn is-primary"
                  data-testid="chat-queue-drain-btn"
                  onClick={() => {
                    onDrainQueued();
                  }}
                >
                  {isRuComposer ? 'Отправить' : 'Send now'}
                </button>
              ) : null}
              <button
                type="button"
                className="sen-chat-queue-text-btn"
                data-testid="chat-queue-clear-btn"
                onClick={onClearQueued}
              >
                {isRuComposer ? 'Очистить' : 'Clear'}
              </button>
            </div>
          </div>
          <div className="sen-chat-queue-list">
            {queuedMessages.map((item, idx) => (
              <div
                key={item.id}
                className="sen-chat-queue-item"
                data-testid="chat-queue-item"
              >
                <span className="sen-chat-queue-idx">#{idx + 1}</span>
                {item.source === 'voice' ? (
                  <span
                    className="sen-chat-queue-source-icon"
                    title={isRuComposer ? 'Голосовое сообщение' : 'Voice dictation'}
                  >
                    <MicIcon size={12} />
                  </span>
                ) : null}
                <span className="sen-chat-queue-text">
                  {item.prompt.trim() ||
                    (item.attachmentCount > 0
                      ? isRuComposer
                        ? `[Вложений: ${item.attachmentCount}]`
                        : `[${item.attachmentCount} attachment(s)]`
                      : '…')}
                </span>
                {item.attachmentCount > 0 && item.prompt.trim() ? (
                  <span className="sen-chat-queue-att-pill">+{item.attachmentCount}</span>
                ) : null}
                {!isStreaming && canSend ? (
                  <button
                    type="button"
                    className="sen-chat-queue-icon-btn"
                    title={isRuComposer ? 'Отправить сейчас' : 'Send now'}
                    aria-label={isRuComposer ? 'Отправить сейчас' : 'Send now'}
                    onClick={() => {
                      onDrainQueued(item.id);
                    }}
                  >
                    <SendIcon size={11} />
                  </button>
                ) : null}
                <button
                  type="button"
                  className="sen-chat-queue-icon-btn"
                  data-testid="chat-queue-remove-btn"
                  title={isRuComposer ? 'Убрать из очереди' : 'Remove from queue'}
                  aria-label={isRuComposer ? 'Убрать из очереди' : 'Remove from queue'}
                  onClick={() => {
                    onRemoveQueued(item.id);
                  }}
                >
                  <CloseXIcon size={11} />
                </button>
              </div>
            ))}
          </div>
        </div>
      ) : null}

      {isDictating || isTranscribing ? (
        <div className="sen-chat-wave-dock" data-testid="chat-voice-dock">
          {isDictating ? (
            <>
              <LiveWaveformVisualizer
                active={isDictating}
                subscribeMicLevel={subscribeMicLevel}
                compact
                quietLabel={listeningLabel}
                speakingLabel={speakingLabel}
                idleLabel={dictateLabel}
                data-testid="chat-dictation-waveform"
              />
              <div className="sen-chat-voice-preview" data-testid="chat-voice-live-preview">
                {liveCommitted || liveVolatile ? (
                  <>
                    {liveCommitted ? <span>{liveCommitted}</span> : null}
                    {liveVolatile ? (
                      <span className="sen-chat-voice-volatile">{liveVolatile}</span>
                    ) : null}
                  </>
                ) : (
                  <span className="sen-chat-voice-hint">
                    {tFallback(
                      tr,
                      'chat.voice.listeningHint',
                      'Listening — text will be inserted into the input when you stop',
                    )}
                  </span>
                )}
              </div>
            </>
          ) : (
            <div className="sen-chat-voice-transcribing" data-testid="chat-voice-transcribing">
              <div className="sen-chat-voice-transcribing-head">
                <span className="sen-chat-voice-spinner" aria-hidden="true" />
                <span>
                  {tFallback(
                    tr,
                    'chat.voice.transcribingHint',
                    'Transcribing speech — inserting into message field…',
                  )}
                </span>
              </div>
              {liveCommitted || liveVolatile ? (
                <div className="sen-chat-voice-preview">
                  {liveCommitted ? <span>{liveCommitted}</span> : null}
                  {liveVolatile ? (
                    <span className="sen-chat-voice-volatile">{liveVolatile}</span>
                  ) : null}
                </div>
              ) : null}
            </div>
          )}
        </div>
      ) : null}

      <div
        ref={composerCardRef}
        className={['sen-chat-composer-card', isDragging || externalDragging ? 'is-dragging' : '']
          .filter(Boolean)
          .join(' ')}
        onDragOver={handleDragOver}
        onDragLeave={handleDragLeave}
        onDrop={handleDrop}
      >
        {/* Rich `/` Slash Command Suggestions Popover anchored ABOVE input */}
        {slashPopoverOpen ? (
          <div
            className="sen-chat-slash-popover"
            role="listbox"
            aria-label={tFallback(tr, 'chat.slash.header', 'Hermes & Harness Commands')}
            data-testid="chat-slash-popover"
          >
            <div className="sen-chat-slash-header">
              <span>{tFallback(tr, 'chat.slash.header', 'Hermes & Harness Commands')}</span>
            </div>
            <div className="sen-chat-slash-list">
              {filteredSlashCommands.length === 0 ? (
                <div className="sen-chat-slash-empty">
                  {tFallback(tr, 'chat.slash.empty', 'No matching commands')}
                </div>
              ) : (
                filteredSlashCommands.map((cmd, idx) => {
                  const active = idx === slashActiveIdx;
                  const normalizedHint = normalizeSlashUsageHint(cmd.command, cmd.usageHint);
                  const catLabel =
                    cmd.category === 'harness'
                      ? tFallback(tr, 'chat.slash.catHarness', 'Harness')
                      : cmd.category === 'plugin'
                        ? tFallback(tr, 'chat.slash.catPlugin', 'Plugin')
                        : tFallback(tr, 'chat.slash.catHermes', 'Hermes');
                  return (
                    <button
                      key={cmd.command}
                      type="button"
                      role="option"
                      aria-selected={active}
                      className={['sen-chat-slash-item', active ? 'is-active' : '']
                        .filter(Boolean)
                        .join(' ')}
                      data-testid={`chat-slash-item-${cmd.command}`}
                      onMouseEnter={() => {
                        setSlashActiveIdx(idx);
                      }}
                      onClick={() => {
                        applySlashSuggestion(cmd);
                      }}
                    >
                      <div className="sen-chat-slash-item-top">
                        <span className="sen-chat-slash-cmd">
                          /{cmd.command}
                          {normalizedHint ? (
                            <span className="sen-chat-slash-arg"> {normalizedHint}</span>
                          ) : null}
                        </span>
                        <span
                          className={[
                            'sen-chat-slash-cat',
                            `is-${cmd.category}`,
                          ].join(' ')}
                        >
                          {catLabel}
                        </span>
                      </div>
                      <div className="sen-chat-slash-desc">{cmd.description}</div>
                    </button>
                  );
                })
              )}
            </div>
          </div>
        ) : null}

        {/* Attachment Preview Chip Strip */}
        {attachments.length > 0 ? (
          <div className="sen-chat-attach-strip">
            {attachments.map((att) => (
              <div
                key={att.id}
                className="sen-chat-attach-chip"
                data-testid={`chat-attachment-chip-${att.id}`}
              >
                {att.kind === 'image' && att.previewDataUrl ? (
                  <img
                    src={att.previewDataUrl}
                    alt={att.name}
                    className="sen-chat-attach-thumb"
                  />
                ) : (
                  <DocumentIcon size={13} />
                )}
                <span className="sen-chat-attach-name">{att.name}</span>
                <span className="sen-chat-attach-size">{formatBytes(att.sizeBytes)}</span>
                <button
                  type="button"
                  className="sen-chat-attach-remove"
                  aria-label={tFallback(tr, 'chat.attach.remove', 'Remove attachment')}
                  data-testid={`chat-attachment-remove-${att.id}`}
                  onClick={() => {
                    setAttachments((prev) => prev.filter((item) => item.id !== att.id));
                  }}
                >
                  <CloseXIcon size={11} />
                </button>
              </div>
            ))}
          </div>
        ) : null}

        {/* Auto-Resizing Textarea */}
        <textarea
          ref={textareaRef}
          rows={1}
          className="sen-chat-composer-input"
          placeholder={placeholder}
          aria-label={placeholder}
          data-testid="chat-composer-input"
          value={draft}
          onChange={(e) => {
            setDraft(e.target.value);
            setSlashDismissed(false);
          }}
          onKeyDown={handleKeyDown}
          onPaste={handlePaste}
        />

        {/* Hidden File Input */}
        <input
          ref={fileInputRef}
          type="file"
          multiple
          accept="image/*,.txt,.md,.json,.ts,.tsx,.js,.jsx,.py,.rs,.toml,.yaml,.yml,.csv,.log,.pdf"
          className="sen-chat-hidden-file-input"
          onChange={handleFileChange}
        />

        {/* Bottom Toolbar Row (matching reference screenshot left-to-right) */}
        <div className="sen-chat-composer-toolbar">
          <div className="sen-chat-toolbar-left">
            <button
              type="button"
              className="sen-chat-toolbar-icon-btn"
              data-testid="chat-attach-btn"
              aria-label={tFallback(tr, 'chat.attach.button', 'Attach files or images')}
              title={tFallback(tr, 'chat.attach.button', 'Attach files or images')}
              onClick={() => {
                fileInputRef.current?.click();
              }}
            >
              <LinkIcon size={15} />
            </button>

            {/* Context Token Meter */}
            <div
              className="sen-chat-context-meter"
              data-testid="chat-context-meter"
              title={`${tFallback(tr, 'chat.context.label', 'Context window')}: ${tFallback(tr, 'chat.context.used', '{used} used', {
                used: `${contextMeter.estimated ? '~' : ''}${contextMeter.usedTokens.toLocaleString()}`,
              })} · ${tFallback(tr, 'chat.context.remaining', '{remaining} left', {
                remaining: contextMeter.remainingTokens.toLocaleString(),
              })} (${contextMeter.contextWindow.toLocaleString()})`}
            >
              <svg
                width="18"
                height="18"
                viewBox="0 0 18 18"
                className="sen-chat-context-ring"
                aria-hidden="true"
              >
                <circle
                  cx="9"
                  cy="9"
                  r={radius}
                  fill="none"
                  stroke="currentColor"
                  strokeOpacity="0.18"
                  strokeWidth="2"
                />
                <circle
                  cx="9"
                  cy="9"
                  r={radius}
                  fill="none"
                  stroke="currentColor"
                  strokeWidth="2"
                  strokeDasharray={circumference}
                  strokeDashoffset={dashOffset}
                  strokeLinecap="round"
                  transform="rotate(-90 9 9)"
                />
              </svg>
              <span className="sen-chat-context-text">
                <span className="sen-chat-context-used">
                  {contextMeter.estimated ? '~' : ''}
                  {formatCompactTokens(contextMeter.usedTokens)}
                </span>
                <span className="sen-chat-context-sep" aria-hidden="true">
                  {' · '}
                </span>
                <span className="sen-chat-context-remaining">
                  {formatCompactTokens(contextMeter.remainingTokens)}
                </span>
              </span>
            </div>

            {/* Per-Provider Model Selector + Visible Routing Label */}
            <div className="sen-chat-popover-anchor sen-chat-model-anchor">
              {(() => {
                const activeProviderIcon = mapProviderKindToIcon(activeAccount?.kind);
                return (
                  <button
                    type="button"
                    className="sen-chat-selector-btn sen-chat-model-trigger"
                    data-testid="chat-model-selector"
                    aria-expanded={modelMenuOpen}
                    title={providerRoutingLabel}
                    onClick={() => {
                      setEffortMenuOpen(false);
                      setModelMenuOpen((prev) => {
                        const next = !prev;
                        if (next && availableModels.length === 0) {
                          onEnsureModelsLoaded();
                        }
                        return next;
                      });
                    }}
                  >
                    {activeProviderIcon ? (
                      <ProviderIcon provider={activeProviderIcon} size={13} />
                    ) : (
                      <SparkleCpuIcon size={13} />
                    )}
                    <span
                      className="sen-chat-provider-routing-label"
                      data-testid="chat-provider-routing-label"
                    >
                      {providerRoutingLabel}
                    </span>
                    <ChevronDownIcon size={12} />
                  </button>
                );
              })()}

              {modelMenuOpen ? (
                <div
                  className="sen-chat-menu-popover sen-chat-model-popover"
                  role="listbox"
                  data-testid="chat-model-popover"
                >
                  {groupedModels.length === 0 ? (
                    <div className="sen-chat-popover-empty">
                      {tFallback(tr, 'chat.model.noConnected', 'No connected models')}
                    </div>
                  ) : (
                    groupedModels.map((group) => {
                      const host = extractHostLabel(group.account?.baseUrl);
                      const pIcon = mapProviderKindToIcon(group.account?.kind);
                      return (
                        <div key={group.providerId} className="sen-chat-model-group">
                          <div className="sen-chat-model-group-head">
                            {pIcon ? <ProviderIcon provider={pIcon} size={12} /> : null}
                            <span>{group.label}</span>
                            {host ? <span className="sen-chat-model-host">{host}</span> : null}
                          </div>
                          {group.models.map((m) => {
                            const selected =
                              m.id === primaryModelId &&
                              (!activeProviderId || m.providerId === activeProviderId);
                            return (
                              <button
                                key={`${m.providerId}:${m.id}`}
                                type="button"
                                role="option"
                                aria-selected={selected}
                                className={['sen-chat-popover-item', selected ? 'is-selected' : '']
                                  .filter(Boolean)
                                  .join(' ')}
                                data-testid={`chat-model-option-${m.providerId}-${m.id}`}
                                onClick={() => {
                                  setModelMenuOpen(false);
                                  onSelectModel(m.providerId, m.id);
                                }}
                              >
                                <span className="sen-chat-popover-item-title">{m.id}</span>
                                <span className="sen-chat-popover-item-meta">
                                  {formatCompactTokens(m.contextWindow)}
                                  {selected ? <CheckIcon size={12} /> : null}
                                </span>
                              </button>
                            );
                          })}
                        </div>
                      );
                    })
                  )}
                </div>
              ) : null}
            </div>

            {/* Reasoning Effort Selector */}
            <div className="sen-chat-popover-anchor" ref={effortAnchorRef}>
              <button
                type="button"
                className={['sen-chat-selector-btn', 'sen-chat-effort-trigger', effortMenuOpen ? 'is-open' : '']
                  .filter(Boolean)
                  .join(' ')}
                data-testid="chat-effort-selector"
                aria-expanded={effortMenuOpen}
                aria-label={tFallback(tr, 'chat.effort.label', 'Reasoning effort')}
                onClick={() => {
                  setModelMenuOpen(false);
                  setWorkdirMenuOpen(false);
                  setEffortMenuOpen((prev) => !prev);
                }}
              >
                <span className={`sen-chat-effort-dot is-tier-${activeTier}`} aria-hidden="true" />
                <span className={`sen-chat-effort-btn-label is-tier-${activeTier}`}>
                  {formatEffortLabel(effectiveEffort, tr)}
                </span>
                <span
                  className={['sen-chat-effort-chevron', effortMenuOpen ? 'is-open' : '']
                    .filter(Boolean)
                    .join(' ')}
                  aria-hidden="true"
                >
                  <ChevronDownIcon size={12} />
                </span>
              </button>

              {effortMenuOpen ? (
                <div
                  className="sen-chat-menu-popover sen-chat-effort-popover"
                  data-testid="chat-effort-popover"
                >
                  <div className="sen-chat-effort-slider-head">
                    <span
                      className={`sen-chat-effort-pill is-tier-${previewTier}`}
                      data-testid="chat-effort-preview-label"
                    >
                      {formatEffortLabel(previewEffort, tr)}
                    </span>
                  </div>

                  <div
                    ref={effortTrackRef}
                    className={['sen-chat-effort-track', effortDragRatio !== null ? 'is-dragging' : '']
                      .filter(Boolean)
                      .join(' ')}
                    role="slider"
                    tabIndex={0}
                    aria-label={tFallback(tr, 'chat.effort.label', 'Reasoning effort')}
                    aria-valuemin={0}
                    aria-valuemax={Math.max(0, effortCount - 1)}
                    aria-valuenow={previewEffortIdx}
                    aria-valuetext={formatEffortLabel(previewEffort, tr)}
                    data-effort-tier={previewTier}
                    style={{ '--effort-ratio': String(displayEffortRatio) } as React.CSSProperties}
                    onPointerDown={handleEffortTrackPointerDown}
                    onKeyDown={handleEffortSliderKeyDown}
                  >
                    <div
                      className={[
                        'sen-chat-effort-fill',
                        `is-tier-${previewTier}`,
                        effortDragRatio !== null ? 'is-dragging' : '',
                      ]
                        .filter(Boolean)
                        .join(' ')}
                      aria-hidden="true"
                    >
                      <div className="sen-chat-effort-sheen" />
                    </div>

                    <div
                      className="sen-chat-effort-stops"
                      role="listbox"
                      aria-label={tFallback(tr, 'chat.effort.label', 'Reasoning effort')}
                    >
                      {availableEfforts.map((eff, idx) => {
                        const stopRatio = effortCount > 1 ? idx / (effortCount - 1) : 1;
                        const selected = eff === effectiveEffort;
                        const covered = idx <= previewEffortIdx && previewTier !== 'off';
                        const label = formatEffortLabel(eff, tr);
                        return (
                          <button
                            key={eff}
                            type="button"
                            role="option"
                            aria-selected={selected}
                            aria-label={label}
                            title={label}
                            data-effort-stop="true"
                            data-testid={`chat-effort-option-${eff}`}
                            className={[
                              'sen-chat-effort-stop',
                              selected ? 'is-selected' : '',
                              covered ? 'is-covered' : '',
                            ]
                              .filter(Boolean)
                              .join(' ')}
                            style={{ '--stop-ratio': String(stopRatio) } as React.CSSProperties}
                            onClick={() => {
                              if (suppressStopClickRef.current) return;
                              commitEffort(eff);
                            }}
                          >
                            <span className="sen-chat-effort-stop-dot" aria-hidden="true" />
                          </button>
                        );
                      })}
                    </div>

                    <div
                      className={[
                        'sen-chat-effort-thumb',
                        `is-tier-${previewTier}`,
                        effortDragRatio !== null ? 'is-dragging' : '',
                      ]
                        .filter(Boolean)
                        .join(' ')}
                      aria-hidden="true"
                    />
                  </div>
                </div>
              ) : null}
            </div>

            {/* Active Working Directory Selector */}
            {(() => {
              const isRu = locale === 'ru';
              const mountedFolders = sharedFolders.filter((f) => f.mounted);
              const unmountedFolders = sharedFolders.filter((f) => !f.mounted);
              const matchedFolder = activeWorkingDir
                ? sharedFolders.find((f) => f.guestPath === activeWorkingDir) ?? null
                : null;
              const isMountedActive = Boolean(matchedFolder?.mounted);
              const activeLabel = matchedFolder
                ? matchedFolder.name
                : activeWorkingDir
                  ? activeWorkingDir.split('/').filter(Boolean).pop() || '~/'
                  : '~/';
              const activeTooltip = activeWorkingDir || '/home/dictator-liberated';

              return (
                <div className="sen-chat-popover-anchor sen-chat-workdir-anchor" ref={workdirAnchorRef}>
                  <button
                    type="button"
                    className={[
                      'sen-chat-selector-btn',
                      'sen-chat-workdir-trigger',
                      isMountedActive ? 'is-mounted' : '',
                      workdirMenuOpen ? 'is-open' : '',
                    ]
                      .filter(Boolean)
                      .join(' ')}
                    data-testid="chat-workdir-selector"
                    aria-expanded={workdirMenuOpen}
                    aria-label={isRu ? 'Рабочая директория агента' : 'Agent working directory'}
                    title={activeTooltip}
                    onClick={() => {
                      setModelMenuOpen(false);
                      setEffortMenuOpen(false);
                      setWorkdirMenuOpen((prev) => !prev);
                    }}
                  >
                    <FolderIcon size={13} />
                    {isMountedActive ? (
                      <span className="sen-chat-workdir-dot" aria-hidden="true" />
                    ) : null}
                    <span className="sen-chat-workdir-label">{activeLabel}</span>
                    {matchedFolder?.readOnly ? (
                      <span className="sen-chat-workdir-ro">RO</span>
                    ) : null}
                    <ChevronDownIcon size={12} />
                  </button>

                  {workdirMenuOpen ? (
                    <div
                      className="sen-chat-menu-popover sen-chat-workdir-popover"
                      role="listbox"
                      data-testid="chat-workdir-popover"
                    >
                      <div className="sen-chat-workdir-head">
                        <span>{isRu ? 'Рабочая директория' : 'Working directory'}</span>
                      </div>

                      <button
                        type="button"
                        role="option"
                        aria-selected={!activeWorkingDir}
                        className={[
                          'sen-chat-popover-item',
                          'sen-chat-workdir-item',
                          !activeWorkingDir ? 'is-selected' : '',
                        ]
                          .filter(Boolean)
                          .join(' ')}
                        data-testid="chat-workdir-option-home"
                        onClick={() => {
                          setWorkdirMenuOpen(false);
                          onSelectWorkingDir(null);
                        }}
                      >
                        <span className="sen-chat-workdir-item-main">
                          <span className="sen-chat-popover-item-title">
                            {isRu ? 'Домашняя папка VM' : 'VM Home'}
                          </span>
                          <span className="sen-chat-workdir-path">/home/dictator-liberated</span>
                        </span>
                        <span className="sen-chat-popover-item-meta">
                          {!activeWorkingDir ? <CheckIcon size={12} /> : null}
                        </span>
                      </button>

                      {mountedFolders.length > 0 ? (
                        <>
                          <div className="sen-chat-workdir-section-label">
                            {isRu ? 'Смонтированные папки' : 'Mounted folders'}
                          </div>
                          {mountedFolders.map((folder) => {
                            const selected = activeWorkingDir === folder.guestPath;
                            return (
                              <button
                                key={folder.id}
                                type="button"
                                role="option"
                                aria-selected={selected}
                                title={folder.hostPath}
                                className={[
                                  'sen-chat-popover-item',
                                  'sen-chat-workdir-item',
                                  selected ? 'is-selected' : '',
                                ]
                                  .filter(Boolean)
                                  .join(' ')}
                                data-testid={`chat-workdir-option-${folder.name}`}
                                onClick={() => {
                                  setWorkdirMenuOpen(false);
                                  onSelectWorkingDir(folder.guestPath);
                                }}
                              >
                                <span className="sen-chat-workdir-item-main">
                                  <span className="sen-chat-workdir-item-row">
                                    <span className="sen-chat-workdir-dot" aria-hidden="true" />
                                    <span className="sen-chat-popover-item-title">
                                      {folder.name}
                                    </span>
                                    <span className="sen-chat-workdir-mode">
                                      {folder.readOnly ? 'RO' : 'RW'}
                                    </span>
                                  </span>
                                  <span className="sen-chat-workdir-path">{folder.guestPath}</span>
                                </span>
                                <span className="sen-chat-popover-item-meta">
                                  {selected ? <CheckIcon size={12} /> : null}
                                </span>
                              </button>
                            );
                          })}
                        </>
                      ) : null}

                      {unmountedFolders.length > 0 ? (
                        <>
                          <div className="sen-chat-workdir-section-label">
                            {!vmReady
                              ? isRu
                                ? 'VM остановлена'
                                : 'VM stopped'
                              : isRu
                                ? 'Ожидают перезапуска VM'
                                : 'Pending VM restart'}
                          </div>
                          {unmountedFolders.map((folder) => (
                            <div
                              key={folder.id}
                              className="sen-chat-workdir-item is-disabled"
                              title={folder.hostPath}
                            >
                              <span className="sen-chat-workdir-item-main">
                                <span className="sen-chat-workdir-item-row">
                                  <span className="sen-chat-popover-item-title">{folder.name}</span>
                                  <span className="sen-chat-workdir-mode">
                                    {folder.readOnly ? 'RO' : 'RW'}
                                  </span>
                                </span>
                                <span className="sen-chat-workdir-path">{folder.guestPath}</span>
                              </span>
                            </div>
                          ))}
                        </>
                      ) : null}

                      {sharedFolders.length === 0 ? (
                        <div className="sen-chat-workdir-empty">
                          {isRu
                            ? 'Нет проброшенных папок'
                            : 'No shared host folders yet'}
                        </div>
                      ) : null}

                      {hasMessages ? (
                        <div className="sen-chat-workdir-fork-hint">
                          {isRu
                            ? 'Смена папки выполнит /fork и перенесёт сессию Hermes'
                            : 'Switching folder runs /fork & moves the Hermes session'}
                        </div>
                      ) : null}

                      <button
                        type="button"
                        className="sen-chat-workdir-footer-btn"
                        data-testid="chat-workdir-manage-btn"
                        onClick={() => {
                          setWorkdirMenuOpen(false);
                          onOpenComputer();
                        }}
                      >
                        <FolderIcon size={12} />
                        <span>
                          {isRu ? 'Настроить общие папки…' : 'Manage shared folders…'}
                        </span>
                      </button>
                    </div>
                  ) : null}
                </div>
              );
            })()}
          </div>

          <div className="sen-chat-toolbar-right">
            <button
              type="button"
              className={['sen-chat-mic-btn', isDictating ? 'is-recording' : '']
                .filter(Boolean)
                .join(' ')}
              aria-label={dictateLabel}
              aria-pressed={isDictating}
              title={
                !speechAvailable
                  ? tFallback(
                      tr,
                      'chat.voice.unavailableTooltip',
                      'Voice input requires Virtual Computer + Whisper',
                    )
                  : dictateLabel
              }
              disabled={isTranscribing || (!isDictating && !speechAvailable)}
              data-testid="chat-mic-btn"
              onClick={handleToggleDictation}
            >
              {isDictating ? <StopIcon size={14} /> : <MicIcon size={15} />}
            </button>

            {isStreaming ? (
              <>
                {canSubmit ? (
                  <button
                    type="button"
                    className="sen-chat-queue-send-btn"
                    aria-label={queueSendLabel}
                    title={queueSendLabel}
                    data-testid="chat-queue-send-btn"
                    onClick={handleSubmit}
                  >
                    <SendIcon size={14} />
                  </button>
                ) : null}
                <button
                  type="button"
                  className="sen-chat-stop-btn"
                  aria-label={stopLabel}
                  title={stopLabel}
                  data-testid="chat-stop-btn"
                  onClick={onStop}
                >
                  <StopIcon size={14} />
                </button>
              </>
            ) : (
              <button
                type="button"
                className="sen-chat-send-btn"
                aria-label={sendLabel}
                title={sendLabel}
                disabled={!canSubmit}
                data-testid="chat-send-btn"
                onClick={handleSubmit}
              >
                <SendIcon size={15} />
              </button>
            )}
          </div>
        </div>
      </div>

      {dictationNotice ? (
        <div className="sen-chat-dictation-hint" role="status">
          <span>{dictationNotice}</span>
          <button
            type="button"
            className="sen-chat-icon-btn"
            aria-label="Dismiss"
            onClick={() => {
              setDictationNotice(null);
            }}
          >
            <CloseXIcon size={12} />
          </button>
        </div>
      ) : null}
    </div>
  );
});

/* ============================================================================
 * Inline Approval Dock (above Chat Composer when app is visible on Chat screen)
 * Security invariant: Return/Enter NEVER approves; Escape ALWAYS declines.
 * ============================================================================ */

interface InlineApprovalDockProps {
  readonly confirmation: RuntimeConfirmRequest;
  readonly locale: SupportedLocale;
  readonly onApprove: (remember: boolean) => void;
  readonly onDecline: () => void;
}

const InlineApprovalDock = memo(function InlineApprovalDock({
  confirmation,
  locale,
  onApprove,
  onDecline,
}: InlineApprovalDockProps) {
  const [remember, setRemember] = useState(false);
  const dockRef = useRef<HTMLDivElement | null>(null);
  const isRu = locale === 'ru';

  useEffect(() => {
    setRemember(false);
  }, [confirmation.id]);

  useEffect(() => {
    const onKeyDown = (e: globalThis.KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        onDecline();
        return;
      }
      if (e.key === 'Enter') {
        const target = e.target as Node | null;
        if (target && dockRef.current?.contains(target)) {
          e.preventDefault();
          e.stopPropagation();
        }
      }
    };
    window.addEventListener('keydown', onKeyDown, true);
    return () => {
      window.removeEventListener('keydown', onKeyDown, true);
    };
  }, [onDecline]);

  const tg = confirmation.telegramPreview ?? null;
  const showRemember = confirmation.allowRememberCheckbox;

  return (
    <div
      ref={dockRef}
      className="sen-chat-inline-approval"
      role="alertdialog"
      aria-label={confirmation.title}
      data-testid="chat-inline-approval"
    >
      <div className="sen-chat-inline-approval-head">
        {tg ? (
          <div className="sen-chat-inline-approval-tg-head">
            <span className="sen-chat-inline-approval-avatar" aria-hidden="true">
              {(tg.recipientName || confirmation.title || 'TG')
                .trim()
                .slice(0, 2)
                .toUpperCase()}
            </span>
            <div className="sen-chat-inline-approval-tg-meta">
              <span className="sen-chat-inline-approval-title">
                {tg.recipientName || confirmation.title}
              </span>
              {tg.recipientUsername ? (
                <span className="sen-chat-inline-approval-sub">
                  {tg.recipientUsername.startsWith('@')
                    ? tg.recipientUsername
                    : `@${tg.recipientUsername}`}
                </span>
              ) : null}
            </div>
          </div>
        ) : (
          <div className="sen-chat-inline-approval-generic-head">
            <span className="sen-chat-inline-approval-dot" aria-hidden="true" />
            <span className="sen-chat-inline-approval-title">{confirmation.title}</span>
          </div>
        )}
      </div>

      {tg?.messageText || confirmation.detailBody ? (
        <div className="sen-chat-inline-approval-body">
          {tg?.messageText || confirmation.detailBody}
        </div>
      ) : null}

      <div className="sen-chat-inline-approval-footer">
        {showRemember ? (
          <label className="sen-chat-inline-approval-remember">
            <input
              type="checkbox"
              checked={remember}
              onChange={(e) => {
                setRemember(e.target.checked);
              }}
            />
            <span>
              {isRu ? 'Всегда разрешать в этом чате' : 'Always allow in this chat'}
            </span>
          </label>
        ) : (
          <span />
        )}

        <div className="sen-chat-inline-approval-actions">
          <button
            type="button"
            className="sen-chat-inline-approval-btn is-decline"
            data-testid="chat-inline-approval-decline"
            onClick={onDecline}
          >
            {isRu ? 'Отклонить (Esc)' : 'Decline (Esc)'}
          </button>
          <button
            type="button"
            className="sen-chat-inline-approval-btn is-approve"
            data-testid="chat-inline-approval-approve"
            onKeyDown={(e) => {
              if (e.key === 'Enter') {
                e.preventDefault();
                e.stopPropagation();
              }
            }}
            onClick={() => {
              onApprove(remember);
            }}
          >
            {tg
              ? isRu
                ? 'Отправить'
                : 'Send'
              : isRu
                ? 'Разрешить'
                : 'Approve'}
          </button>
        </div>
      </div>
    </div>
  );
});

/* ============================================================================
 * Inline Secret Request Dock (above Chat Composer when assistant requests a secret)
 * ============================================================================ */

interface SecretRequestBridgeExt {
  readonly approvePendingSecret?: (
    id: string,
    val: string,
    opts?: { name?: string; exportToVm?: boolean },
  ) => Promise<AppSnapshot>;
  readonly declinePendingSecret?: (id: string) => Promise<AppSnapshot>;
}

interface InlineSecretRequestDockProps {
  readonly request: PendingSecretRequest;
  readonly locale: SupportedLocale;
  readonly onConfirm: (
    requestId: string,
    value: string,
    opts: { readonly name: string; readonly exportToVm: boolean },
  ) => Promise<void>;
  readonly onCancel: (requestId: string) => Promise<void>;
}

const InlineSecretRequestDock = memo(function InlineSecretRequestDock({
  request,
  locale,
  onConfirm,
  onCancel,
}: InlineSecretRequestDockProps) {
  const isRu = locale === 'ru';
  const [collapsed, setCollapsed] = useState(false);
  const [keyName, setKeyName] = useState(request.secretName);
  const [secretValue, setSecretValue] = useState('');
  const [showValue, setShowValue] = useState(false);
  const [submitting, setSubmitting] = useState(false);

  useEffect(() => {
    setCollapsed(false);
    setKeyName(request.secretName);
    setSecretValue('');
    setShowValue(false);
    setSubmitting(false);
  }, [request.id, request.secretName]);

  const title = isRu ? 'Запись секрета' : 'Save Secret';
  const subtitle = isRu
    ? 'Агент хочет сохранить секрет в вашем зашифрованном хранилище.'
    : 'The assistant wants to save a secret in your encrypted vault.';

  const handleConfirm = useCallback(async () => {
    if (!secretValue.trim() || submitting) return;
    setSubmitting(true);
    try {
      await onConfirm(request.id, secretValue, {
        name: keyName.trim() || request.secretName,
        exportToVm: true,
      });
    } finally {
      setSubmitting(false);
    }
  }, [keyName, onConfirm, request.id, request.secretName, secretValue, submitting]);

  const handleCancel = useCallback(async () => {
    if (submitting) return;
    setSubmitting(true);
    try {
      await onCancel(request.id);
    } finally {
      setSubmitting(false);
    }
  }, [onCancel, request.id, submitting]);

  return (
    <div
      className="sen-chat-inline-secret"
      role="region"
      aria-label={title}
      data-testid="chat-inline-secret"
    >
      <div className="sen-chat-inline-secret-head">
        <span className="sen-chat-inline-secret-icon" aria-hidden="true">
          <ShieldCheckIcon size={18} />
        </span>
        <div className="sen-chat-inline-secret-meta">
          <span className="sen-chat-inline-secret-title">{title}</span>
          <span className="sen-chat-inline-secret-sub">{subtitle}</span>
        </div>
        <button
          type="button"
          className={`sen-chat-inline-secret-toggle${collapsed ? ' is-collapsed' : ''}`}
          data-testid="chat-secret-collapse-btn"
          aria-expanded={!collapsed}
          aria-label={
            collapsed
              ? isRu
                ? 'Развернуть форму секрета'
                : 'Expand secret form'
              : isRu
                ? 'Свернуть форму секрета'
                : 'Collapse secret form'
          }
          onClick={() => {
            setCollapsed((prev) => !prev);
          }}
        >
          <ChevronDownIcon size={15} />
        </button>
      </div>

      {!collapsed ? (
        <div className="sen-chat-inline-secret-body">
          <div className="sen-chat-inline-secret-grid">
            <label className="sen-chat-inline-secret-label" htmlFor={`sen-secret-key-${request.id}`}>
              {isRu ? 'Ключ' : 'Key'}
            </label>
            <input
              id={`sen-secret-key-${request.id}`}
              type="text"
              className="sen-chat-inline-secret-input"
              data-testid="chat-secret-key-input"
              autoComplete="off"
              spellCheck={false}
              value={keyName}
              disabled={submitting}
              onChange={(e) => {
                setKeyName(e.target.value);
              }}
            />

            <label
              className="sen-chat-inline-secret-label"
              htmlFor={`sen-secret-val-${request.id}`}
            >
              {isRu ? 'Значение' : 'Value'}
            </label>
            <div className="sen-chat-inline-secret-value-wrap">
              <input
                id={`sen-secret-val-${request.id}`}
                type={showValue ? 'text' : 'password'}
                className="sen-chat-inline-secret-input is-with-eye"
                data-testid="chat-secret-value-input"
                autoComplete="off"
                spellCheck={false}
                placeholder={isRu ? 'Введите значение секрета…' : 'Enter secret value…'}
                value={secretValue}
                disabled={submitting}
                onChange={(e) => {
                  setSecretValue(e.target.value);
                }}
              />
              <button
                type="button"
                className="sen-chat-inline-secret-eye"
                data-testid="chat-secret-toggle-visibility"
                aria-label={
                  showValue
                    ? isRu
                      ? 'Скрыть значение'
                      : 'Hide value'
                    : isRu
                      ? 'Показать значение'
                      : 'Show value'
                }
                aria-pressed={showValue}
                disabled={submitting}
                onClick={() => {
                  setShowValue((prev) => !prev);
                }}
              >
                {showValue ? <EyeOffIcon size={15} /> : <EyeIcon size={15} />}
              </button>
            </div>

            <span className="sen-chat-inline-secret-label">
              {isRu ? 'Описание' : 'Description'}
            </span>
            <div className="sen-chat-inline-secret-reason" data-testid="chat-secret-reason">
              {request.reason}
            </div>
          </div>

          <div className="sen-chat-inline-secret-actions">
            <button
              type="button"
              className="sen-chat-inline-secret-btn is-cancel"
              data-testid="chat-secret-cancel-btn"
              disabled={submitting}
              onClick={() => {
                void handleCancel();
              }}
            >
              {isRu ? 'Отменить' : 'Cancel'}
            </button>
            <button
              type="button"
              className="sen-chat-inline-secret-btn is-confirm"
              data-testid="chat-secret-confirm-btn"
              disabled={!secretValue.trim() || submitting}
              onClick={() => {
                void handleConfirm();
              }}
            >
              <CheckIcon size={14} />
              <span>{isRu ? 'Подтвердить' : 'Confirm'}</span>
            </button>
          </div>
        </div>
      ) : null}
    </div>
  );
});

/* ============================================================================
 * Main ChatScreen Component
 * ============================================================================ */

export function ChatScreen(props: ChatScreenProps = {}) {
  const {
    pendingConfirmation = null,
    onApproveConfirmation,
    onDeclineConfirmation,
    pendingOpenConversationId = null,
    onConsumePendingConversation,
  } = props;
  const { bridge, snapshot, runAction, pushToast } = useBridge();
  const tr = useMemo(() => createTranslator(snapshot.locale), [snapshot.locale]);
  const dir = getDirection(snapshot.locale);
  const pendingSecretRequest = snapshot.secrets.pendingRequests[0] ?? null;

  const handleConfirmPendingSecret = useCallback(
    async (
      requestId: string,
      value: string,
      opts: { readonly name: string; readonly exportToVm: boolean },
    ) => {
      const isRuLocale = snapshot.locale === 'ru';
      try {
        await runAction(async (b) => {
          const ext = b as unknown as SecretRequestBridgeExt;
          if (typeof ext.approvePendingSecret === 'function') {
            return ext.approvePendingSecret(requestId, value, {
              name: opts.name,
              exportToVm: opts.exportToVm,
            });
          }
          const req = snapshot.secrets.pendingRequests.find((r) => r.id === requestId);
          if ((req && opts.name !== req.secretName) || !opts.exportToVm) {
            await b.saveSecret(opts.name, value, opts.exportToVm);
            return b.respondSecretRequest(requestId, null);
          }
          return b.respondSecretRequest(requestId, value);
        });
        pushToast({
          id: `chat-secret-saved-${Date.now()}`,
          text: isRuLocale
            ? `Секрет «${opts.name}» сохранён в хранилище.`
            : `Secret "${opts.name}" saved to vault.`,
          tone: 'success',
        });
      } catch (err) {
        const msg = err instanceof Error ? err.message : String(err);
        pushToast({
          id: `chat-secret-err-${Date.now()}`,
          text: isRuLocale
            ? `Не удалось сохранить секрет: ${msg}`
            : `Failed to save secret: ${msg}`,
          tone: 'error',
        });
      }
    },
    [pushToast, runAction, snapshot.locale, snapshot.secrets.pendingRequests],
  );

  const handleCancelPendingSecret = useCallback(
    async (requestId: string) => {
      const isRuLocale = snapshot.locale === 'ru';
      try {
        await runAction((b) => {
          const ext = b as unknown as SecretRequestBridgeExt;
          if (typeof ext.declinePendingSecret === 'function') {
            return ext.declinePendingSecret(requestId);
          }
          return b.respondSecretRequest(requestId, null);
        });
      } catch (err) {
        const msg = err instanceof Error ? err.message : String(err);
        pushToast({
          id: `chat-secret-cancel-err-${Date.now()}`,
          text: isRuLocale
            ? `Не удалось отклонить запрос секрета: ${msg}`
            : `Failed to decline secret request: ${msg}`,
          tone: 'error',
        });
      }
    },
    [pushToast, runAction, snapshot.locale],
  );

  const clientCache = useMemo(() => getChatClientCache(bridge), [bridge]);

  const [railOpen, setRailOpen] = useState(true);
  const [vncPaneOpen, setVncPaneOpen] = useState(false);
  const [vncPaneWidth, setVncPaneWidth] = useState(480);
  const [vncStatus, setVncStatus] = useState<VncConnectionStatus>('disconnected');
  const [vncResizing, setVncResizing] = useState(false);
  const shellRef = useRef<HTMLDivElement | null>(null);
  const desktopAddon = snapshot.plugins.vmAddons.find((a) => a.id === 'desktop');
  const isDesktopAvailable = Boolean(
    isComponentStrictlyInstalled(desktopAddon, snapshot.vm.desktopInstalled) &&
      snapshot.vm.phase === 'Ready',
  );
  const [channelFilter, setChannelFilter] = useState<ChannelFilter>('all');
  const [conversations, setConversations] = useState<readonly NormalizedSummary[]>(
    () => clientCache.conversations ?? [],
  );
  const [activeConvId, setActiveConvId] = useState<string | null>(() => clientCache.activeConvId);
  const [messages, setMessages] = useState<readonly NormalizedMessage[]>(() =>
    clientCache.activeConvId
      ? (clientCache.messagesByConvId.get(clientCache.activeConvId) ?? [])
      : [],
  );
  const [isLoadingConversations, setIsLoadingConversations] = useState<boolean>(
    () => Boolean(bridge.hermesListConversations) && clientCache.conversations === null,
  );
  const [isLoadingThread, setIsLoadingThread] = useState<boolean>(
    () =>
      Boolean(bridge.hermesListConversations) &&
      clientCache.conversations === null,
  );
  const [streamingOverlay, setStreamingOverlay] = useState<StreamingOverlayState | null>(null);
  const [queuedMessages, setQueuedMessages] = useState<readonly HermesQueuedMessage[]>([]);
  const [externalDraft, setExternalDraft] = useState<string | null>(null);
  const [rawSlashCommands, setRawSlashCommands] = useState<readonly SlashCommandDescriptor[]>(
    FALLBACK_SLASH_COMMANDS,
  );
  const slashCommands = useMemo(
    () => rawSlashCommands.map((cmd) => localizeSlashCommand(cmd, snapshot.locale, tr)),
    [rawSlashCommands, snapshot.locale, tr],
  );
  const [userScrolledUp, setUserScrolledUp] = useState(false);
  const [editingHeaderTitle, setEditingHeaderTitle] = useState(false);
  const [headerTitleDraft, setHeaderTitleDraft] = useState('');
  const headerRenameCancelledRef = useRef(false);
  const [dragOverlay, setDragOverlay] = useState<DragDropOverlayState>(EMPTY_DRAG_OVERLAY);
  const [pendingDroppedFiles, setPendingDroppedFiles] = useState<readonly File[] | null>(null);
  const [pendingDroppedAttachments, setPendingDroppedAttachments] = useState<
    readonly HermesChatAttachmentInput[] | null
  >(null);
  const dragDepthRef = useRef(0);

  const activeConvIdRef = useRef<string | null>(clientCache.activeConvId);
  activeConvIdRef.current = activeConvId;

  const primaryModelIdRef = useRef<string | null>(snapshot.models.primaryModelId);
  primaryModelIdRef.current = snapshot.models.primaryModelId;

  const navGenerationRef = useRef(0);
  const threadFetchSeqRef = useRef(0);
  const creatingConvRef = useRef(false);
  const sendEpochSeqRef = useRef(0);
  const streamingOverlayRef = useRef<StreamingOverlayState | null>(null);
  const activeSendEpochByConvRef = useRef<Map<string, number>>(new Map());
  const settledEpochsRef = useRef<Map<number, NormalizedMessage['status']>>(new Map());
  const settledStreamsRef = useRef<Map<string, NormalizedMessage>>(new Map());
  const syncedStreamMsgIdsRef = useRef<Set<string>>(new Set());
  const prefetchInFlightRef = useRef<Set<string>>(new Set());

  const setOverlaySynced = useCallback((next: StreamingOverlayState | null) => {
    streamingOverlayRef.current = next;
    setStreamingOverlay(next);
  }, []);

  const recordSettledMessage = useCallback((msg: NormalizedMessage) => {
    const map = settledStreamsRef.current;
    if (msg.id) {
      map.set(msg.id, msg);
      if (map.size > 64) {
        const oldest = map.keys().next().value;
        if (oldest !== undefined) map.delete(oldest);
      }
    }
  }, []);

  const threadRef = useRef<HTMLDivElement | null>(null);
  const stickToBottomRef = useRef(true);
  const autoFetchedProvidersRef = useRef<Set<string>>(new Set());

  const handleEnsureModelsLoaded = useCallback(() => {
    const activeId = snapshot.models.activeProviderId;
    if (!activeId) return;
    const activeAcc = snapshot.models.accounts.find((a) => a.id === activeId);
    const canFetch = Boolean(
      activeAcc && (activeAcc.connected || activeAcc.authMethod === 'local-loopback'),
    );
    if (!canFetch) return;
    void runAction((b) => b.fetchProviderModels(activeId)).catch(() => undefined);
  }, [snapshot.models.activeProviderId, snapshot.models.accounts, runAction]);

  useEffect(() => {
    const activeId = snapshot.models.activeProviderId;
    if (
      !activeId ||
      snapshot.models.availableModels.length > 0 ||
      snapshot.models.modelsFetchError ||
      autoFetchedProvidersRef.current.has(activeId)
    ) {
      return;
    }
    const activeAcc = snapshot.models.accounts.find((a) => a.id === activeId);
    const canAutoFetch = Boolean(
      activeAcc && (activeAcc.connected || activeAcc.authMethod === 'local-loopback'),
    );
    if (!canAutoFetch) return;
    autoFetchedProvidersRef.current.add(activeId);
    void runAction((b) => b.fetchProviderModels(activeId)).catch(() => undefined);
  }, [
    snapshot.models.activeProviderId,
    snapshot.models.accounts,
    snapshot.models.availableModels.length,
    snapshot.models.modelsFetchError,
    runAction,
  ]);

  const isModelConfigured = Boolean(snapshot.models.activeProviderId && snapshot.models.primaryModelId);
  const isVmReady = snapshot.vm.phase === 'Ready';
  const isVmBusy =
    snapshot.vm.phase === 'Starting' ||
    snapshot.vm.phase === 'Provisioning' ||
    snapshot.vm.phase === 'InstallingPlugin';
  const isChatReady = isVmReady && isModelConfigured;

  const orbMode: ParticleOrbMode =
    snapshot.vm.phase === 'Failed'
      ? 'error'
      : isChatReady
        ? 'ready'
        : 'idle';

  // Fetch Hermes & Harness slash commands for the composer popover
  const vmServicesKey = snapshot.plugins.vmServices
    .map((s) => `${s.id}:${s.installed ? 1 : 0}`)
    .join(',');
  useEffect(() => {
    if (!bridge.hermesListSlashCommands) {
      setRawSlashCommands(FALLBACK_SLASH_COMMANDS);
      return;
    }
    let cancelled = false;
    void bridge
      .hermesListSlashCommands()
      .then((list) => {
        if (!cancelled && Array.isArray(list) && list.length > 0) {
          setRawSlashCommands(list);
        }
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [bridge, snapshot.locale, vmServicesKey]);

  const refreshQueuedMessages = useCallback(
    async (targetId: string | null) => {
      if (!targetId || !bridge.hermesGetQueuedMessages) {
        setQueuedMessages([]);
        return;
      }
      try {
        const items = await bridge.hermesGetQueuedMessages(targetId);
        if (activeConvIdRef.current === targetId) {
          setQueuedMessages(items);
        }
      } catch {
        // Ignore transient queue fetch errors
      }
    },
    [bridge],
  );

  useEffect(() => {
    if (!bridge.onChatQueueUpdated) {
      return undefined;
    }
    return bridge.onChatQueueUpdated((evt) => {
      if (evt.conversationId && evt.conversationId === activeConvIdRef.current) {
        setQueuedMessages(evt.items);
      }
    });
  }, [bridge]);

  const refreshActiveConversation = useCallback(
    async (targetId: string) => {
      if (!bridge.hermesGetConversation) return;
      void refreshQueuedMessages(targetId);
      const fetchSeq = ++threadFetchSeqRef.current;
      try {
        const detailRaw = await bridge.hermesGetConversation(targetId);
        const detail = normalizeDetail(detailRaw);
        if (activeConvIdRef.current !== targetId || threadFetchSeqRef.current !== fetchSeq) {
          return;
        }
        setCachedMessages(clientCache, targetId, detail.messages);

        setConversations((prev) => {
          const next = prev.some((c) => c.id === detail.summary.id)
            ? prev.map((c) => (c.id === detail.summary.id ? detail.summary : c))
            : [detail.summary, ...prev];
          clientCache.conversations = next;
          return next;
        });

        const mergedMessages = detail.messages.map((m) => {
          if (m.role !== 'assistant') return m;
          const settled = settledStreamsRef.current.get(m.id);
          if (settled) {
            return {
              ...m,
              content: settled.content.length >= m.content.length ? settled.content : m.content,
              status: settled.status,
              error: settled.error ?? m.error,
              toolInvocations:
                settled.toolInvocations && settled.toolInvocations.length > 0
                  ? settled.toolInvocations
                  : m.toolInvocations,
              reasoning: settled.reasoning ?? m.reasoning,
              thinkingDurationMs: settled.thinkingDurationMs ?? m.thinkingDurationMs,
            };
          }
          return m;
        });

        for (const m of mergedMessages) {
          if (m.role === 'assistant' && m.status !== 'streaming') {
            recordSettledMessage(m);
          }
        }

        setCachedMessages(clientCache, targetId, mergedMessages);
        setMessages(mergedMessages);
        const activeStreaming = mergedMessages.find((m) => m.status === 'streaming');
        if (activeStreaming && !settledStreamsRef.current.has(activeStreaming.id)) {
          const prevOverlay = streamingOverlayRef.current;
          const sameOverlay = Boolean(
            prevOverlay &&
            prevOverlay.conversationId === targetId &&
            (prevOverlay.messageId === activeStreaming.id ||
              prevOverlay.messageId.startsWith('temp-')),
          );
          let mergedStreamTools: readonly HermesToolInvocation[] =
            activeStreaming.toolInvocations ?? [];
          if (sameOverlay && prevOverlay) {
            for (const liveTool of prevOverlay.toolInvocations) {
              mergedStreamTools = upsertToolInvocation(mergedStreamTools, liveTool);
            }
          }
          const backendStartMs =
            activeStreaming.createdAtMs && activeStreaming.createdAtMs > 0
              ? activeStreaming.createdAtMs
              : Date.now();
          const resolvedStartMs =
            sameOverlay && prevOverlay
              ? Math.min(prevOverlay.thinkingStartedAtMs, backendStartMs)
              : backendStartMs;
          setOverlaySynced({
            conversationId: targetId,
            messageId: activeStreaming.id,
            content:
              sameOverlay &&
              prevOverlay &&
              prevOverlay.content.length > activeStreaming.content.length
                ? prevOverlay.content
                : activeStreaming.content,
            model: activeStreaming.model ?? primaryModelIdRef.current,
            toolInvocations: mergedStreamTools,
            reasoning:
              sameOverlay && prevOverlay && prevOverlay.reasoning.length > 0
                ? prevOverlay.reasoning
                : activeStreaming.reasoning ?? '',
            thinkingStartedAtMs: resolvedStartMs,
            thinkingDurationMs:
              sameOverlay && prevOverlay
                ? prevOverlay.thinkingDurationMs
                : activeStreaming.thinkingDurationMs ?? null,
          });
        } else if (streamingOverlayRef.current?.conversationId === targetId) {
          setOverlaySynced(null);
        }
      } catch {
        // Keep current thread silently if fetch fails
      } finally {
        if (activeConvIdRef.current === targetId) {
          setIsLoadingThread(false);
        }
      }
    },
    [bridge, clientCache, recordSettledMessage, setOverlaySynced],
  );

  const loadConversations = useCallback(
    async (selectFirstIfNone: boolean, refreshActive = false) => {
      if (!bridge.hermesListConversations) {
        setIsLoadingConversations(false);
        setIsLoadingThread(false);
        return;
      }
      const navGenAtStart = navGenerationRef.current;
      try {
        const list = await bridge.hermesListConversations();
        const normalized = list.map(normalizeSummary);
        clientCache.conversations = normalized;
        setConversations(normalized);
        if (
          selectFirstIfNone &&
          navGenerationRef.current === navGenAtStart &&
          !activeConvIdRef.current &&
          normalized.length > 0
        ) {
          const first = normalized[0];
          if (first) {
            activeConvIdRef.current = first.id;
            clientCache.activeConvId = first.id;
            setActiveConvId(first.id);
            const cachedMsgs = clientCache.messagesByConvId.get(first.id);
            if (cachedMsgs) {
              setMessages(cachedMsgs);
              setIsLoadingThread(false);
            } else {
              setIsLoadingThread(true);
            }
            await refreshActiveConversation(first.id);
          }
        } else if (selectFirstIfNone && normalized.length === 0) {
          setIsLoadingThread(false);
        } else if (refreshActive && activeConvIdRef.current) {
          await refreshActiveConversation(activeConvIdRef.current);
        }
      } catch {
        setIsLoadingThread(false);
      } finally {
        setIsLoadingConversations(false);
      }
    },
    [bridge, clientCache, refreshActiveConversation],
  );

  useEffect(() => {
    void loadConversations(true, true);
  }, [loadConversations]);

  useEffect(() => {
    const cleanId = pendingOpenConversationId?.trim();
    if (!cleanId) return;
    navGenerationRef.current += 1;
    activeConvIdRef.current = cleanId;
    clientCache.activeConvId = cleanId;
    setActiveConvId(cleanId);
    stickToBottomRef.current = true;
    setUserScrolledUp(false);
    void loadConversations(false);
    void refreshActiveConversation(cleanId);
    onConsumePendingConversation?.();
  }, [
    pendingOpenConversationId,
    onConsumePendingConversation,
    clientCache,
    loadConversations,
    refreshActiveConversation,
  ]);

  // Jump directly to a specific conversation when opened from the system-wide AiParticleOrb reply popup
  useEffect(() => {
    let mounted = true;
    const openTargetConversation = (convId: string) => {
      const cleanId = convId.trim();
      if (!mounted || !cleanId) return;
      navGenerationRef.current += 1;
      activeConvIdRef.current = cleanId;
      clientCache.activeConvId = cleanId;
      setActiveConvId(cleanId);
      stickToBottomRef.current = true;
      setUserScrolledUp(false);
      void loadConversations(false);
      void refreshActiveConversation(cleanId);
    };

    const handleWindowEvent = (ev: Event) => {
      const custom = ev as CustomEvent<{ readonly conversationId?: string }>;
      const id = custom.detail.conversationId;
      if (typeof id === 'string' && id.trim()) {
        openTargetConversation(id);
      }
    };
    window.addEventListener('dictator-liberated:open-chat', handleWindowEvent);

    let unlistenTauri: (() => void) | null = null;
    if (isTauriRuntime()) {
      void import('@tauri-apps/api/core')
        .then(({ invoke }) => invoke<string | null>('take_pending_open_conversation'))
        .then((pendingId) => {
          if (mounted && typeof pendingId === 'string' && pendingId.trim()) {
            openTargetConversation(pendingId);
          }
        })
        .catch(() => undefined);

      void import('@tauri-apps/api/event')
        .then(({ listen }) =>
          listen<{ readonly conversationId?: string }>('chat://open-conversation', (evt) => {
            const id = evt.payload.conversationId;
            if (typeof id === 'string' && id.trim()) {
              openTargetConversation(id);
            }
          }),
        )
        .then((fn) => {
          if (mounted) {
            unlistenTauri = fn;
          } else {
            fn();
          }
        })
        .catch(() => undefined);
    }

    return () => {
      mounted = false;
      window.removeEventListener('dictator-liberated:open-chat', handleWindowEvent);
      unlistenTauri?.();
    };
  }, [clientCache, loadConversations, refreshActiveConversation]);

  // Refresh conversations + active thread when global OS voice prompt or backend updates Hermes chats
  useEffect(() => {
    const ext = bridge as unknown as ChatBridgeExt;
    if (typeof ext.onChatConversationsUpdated !== 'function') {
      return undefined;
    }

    return ext.onChatConversationsUpdated((payload) => {
      if (creatingConvRef.current) {
        return;
      }
      const rec = isRecord(payload) ? payload : null;
      const updatedConvId =
        typeof payload === 'string' && payload.trim()
          ? payload.trim()
          : rec && typeof rec.conversationId === 'string' && rec.conversationId.trim()
            ? rec.conversationId.trim()
            : rec && typeof rec.id === 'string' && rec.id.trim()
              ? rec.id.trim()
              : null;
      const isBackgroundTelegram = rec?.channel === 'telegram';

      if (updatedConvId) {
        if (
          activeConvIdRef.current === null ||
          (!isBackgroundTelegram &&
            activeConvIdRef.current !== updatedConvId &&
            !streamingOverlayRef.current)
        ) {
          navGenerationRef.current += 1;
          activeConvIdRef.current = updatedConvId;
          setActiveConvId(updatedConvId);
          stickToBottomRef.current = true;
          setUserScrolledUp(false);
        }
        if (activeConvIdRef.current === updatedConvId) {
          void refreshActiveConversation(updatedConvId);
        }
        void loadConversations(false);
        return;
      }

      if (activeConvIdRef.current) {
        void loadConversations(false);
        void refreshActiveConversation(activeConvIdRef.current);
      } else {
        void loadConversations(true);
      }
    });
  }, [bridge, loadConversations, refreshActiveConversation]);

  // Subscribe to real-time SSE token deltas, tool invocations, usage & AI title updates
  useEffect(() => {
    const recordSettledEpoch = (conversationId: string, status: NormalizedMessage['status']) => {
      const epoch = activeSendEpochByConvRef.current.get(conversationId);
      if (epoch !== undefined) {
        const epochs = settledEpochsRef.current;
        epochs.set(epoch, status);
        if (epochs.size > 64) {
          const oldest = epochs.keys().next().value;
          if (oldest !== undefined) epochs.delete(oldest);
        }
      }
    };

    const handleStreamPayload = (rawEvt: HermesChatStreamEvent) => {
      const evt = normalizeStreamEvt(rawEvt);
      if (!evt.conversationId) return;

      if (evt.contextUsage || evt.title) {
        setConversations((prev) =>
          prev.map((c) =>
            c.id === evt.conversationId
              ? {
                  ...c,
                  ...(evt.contextUsage ? { contextUsage: evt.contextUsage } : {}),
                  ...(evt.title ? { title: evt.title, titleAutoGenerated: true } : {}),
                }
              : c,
          ),
        );
      }

      if (!evt.done) {
        if (evt.conversationId !== activeConvIdRef.current) return;
        if (evt.messageId && settledStreamsRef.current.has(evt.messageId)) return;
        if (!evt.delta && !evt.reasoningDelta && !evt.toolInvocation) return;
        const prev = streamingOverlayRef.current;
        if (prev === null && evt.messageId && !syncedStreamMsgIdsRef.current.has(evt.messageId)) {
          syncedStreamMsgIdsRef.current.add(evt.messageId);
          if (syncedStreamMsgIdsRef.current.size > 64) {
            const oldest = syncedStreamMsgIdsRef.current.values().next().value;
            if (oldest !== undefined) syncedStreamMsgIdsRef.current.delete(oldest);
          }
          void refreshActiveConversation(evt.conversationId);
        }
        const sameTarget =
          prev && prev.conversationId === evt.conversationId && prev.messageId === evt.messageId;
        const sameConv = prev && prev.conversationId === evt.conversationId;
        const existingTools = sameConv ? prev.toolInvocations : [];
        let nextTools = evt.toolInvocation
          ? upsertToolInvocation(existingTools, evt.toolInvocation)
          : existingTools;
        if (evt.delta.length > 0 && nextTools.some((t) => t.status === 'running' && t.source === 'standard')) {
          const nowMs = Date.now();
          nextTools = nextTools.map((t) =>
            t.status === 'running' && t.source === 'standard'
              ? {
                  ...t,
                  status: 'completed' as HermesToolInvocationStatus,
                  finishedAtMs: t.finishedAtMs ?? Math.max(t.startedAtMs, nowMs),
                }
              : t,
          );
        }
        const startedAtMs = sameConv ? prev.thinkingStartedAtMs : Date.now();
        const prevReasoning = sameConv ? prev.reasoning : '';
        const nextReasoning = evt.reasoningDelta
          ? prevReasoning + evt.reasoningDelta
          : prevReasoning;
        const prevContent = sameTarget
          ? prev.content
          : sameConv && prev.messageId.startsWith('temp-')
            ? prev.content
            : '';
        const nextContent = prevContent + evt.delta;
        const prevDuration = sameConv ? prev.thinkingDurationMs : null;
        const nextDuration =
          prevDuration !== null
            ? prevDuration
            : prevContent.length === 0 && evt.delta.length > 0
              ? Math.max(0, Date.now() - startedAtMs)
              : null;
        const nextOverlay: StreamingOverlayState = {
          conversationId: evt.conversationId,
          messageId: sameTarget
            ? prev.messageId
            : evt.messageId || prev?.messageId || `stream-${Date.now()}`,
          content: nextContent,
          model: prev?.model ?? primaryModelIdRef.current,
          toolInvocations: nextTools,
          reasoning: nextReasoning,
          thinkingStartedAtMs: startedAtMs,
          thinkingDurationMs: nextDuration,
        };
        setOverlaySynced(nextOverlay);
        return;
      }

      // Stream completed / cancelled / errored
      const prev = streamingOverlayRef.current;
      const sameConvPrev = prev && prev.conversationId === evt.conversationId;
      const accumulated =
        evt.fullText ??
        ((sameConvPrev ? prev.content : '') + evt.delta);
      const finalReasoning =
        ((sameConvPrev ? prev.reasoning : '') + evt.reasoningDelta).trim() || null;
      const finalThinkingDurationMs = finalReasoning
        ? sameConvPrev
          ? (prev.thinkingDurationMs ?? Math.max(0, Date.now() - prev.thinkingStartedAtMs))
          : null
        : null;
      const rawFinalTools =
        sameConvPrev
          ? evt.toolInvocation
            ? upsertToolInvocation(prev.toolInvocations, evt.toolInvocation)
            : prev.toolInvocations
          : evt.toolInvocation
            ? [evt.toolInvocation]
            : [];
      const finalStatus: NormalizedMessage['status'] = evt.error
        ? 'error'
        : evt.cancelled
          ? 'cancelled'
          : 'complete';
      const settledNowMs = Date.now();
      const finalTools = finalizeRunningTools(rawFinalTools, finalStatus, settledNowMs);

      const settledMsg: NormalizedMessage = {
        id:
          evt.messageId ||
          (sameConvPrev ? prev.messageId : `msg-a-${Date.now()}`),
        role: 'assistant',
        content: accumulated,
        createdAtMs: Date.now(),
        model:
          (sameConvPrev ? prev.model : null) ??
          primaryModelIdRef.current,
        status: finalStatus,
        error: evt.error,
        ...(finalTools.length > 0 ? { toolInvocations: finalTools } : {}),
        ...(finalReasoning ? { reasoning: finalReasoning } : {}),
        ...(finalThinkingDurationMs !== null ? { thinkingDurationMs: finalThinkingDurationMs } : {}),
      };
      recordSettledMessage(settledMsg);
      recordSettledEpoch(evt.conversationId, finalStatus);

      if (evt.conversationId === activeConvIdRef.current) {
        threadFetchSeqRef.current += 1;
        setOverlaySynced(null);
        let missedThreadSync = false;
        setMessages((prevMsgs) => {
          const idx = prevMsgs.findIndex(
            (m) =>
              (evt.messageId && m.id === evt.messageId) ||
              (m.role === 'assistant' && (m.status === 'streaming' || m.id.startsWith('temp-a-'))),
          );
          if (idx < 0) {
            missedThreadSync = true;
          }
          const resolvedContent =
            accumulated || (idx >= 0 ? (prevMsgs[idx]?.content ?? '') : '');
          const rawMergedTools =
            finalTools.length > 0
              ? finalTools
              : idx >= 0
                ? prevMsgs[idx]?.toolInvocations
                : undefined;
          const mergedTools = rawMergedTools
            ? finalizeRunningTools(rawMergedTools, finalStatus, settledNowMs)
            : undefined;
          const nextMsg: NormalizedMessage = {
            id: evt.messageId || (idx >= 0 ? (prevMsgs[idx]?.id ?? settledMsg.id) : settledMsg.id),
            role: 'assistant',
            content: resolvedContent,
            createdAtMs: idx >= 0 ? (prevMsgs[idx]?.createdAtMs ?? Date.now()) : Date.now(),
            model: (idx >= 0 ? prevMsgs[idx]?.model : null) ?? primaryModelIdRef.current,
            status: finalStatus,
            error: evt.error,
            ...(mergedTools && mergedTools.length > 0 ? { toolInvocations: mergedTools } : {}),
            ...(finalReasoning ? { reasoning: finalReasoning } : {}),
            ...(finalThinkingDurationMs !== null
              ? { thinkingDurationMs: finalThinkingDurationMs }
              : {}),
          };
          const nextList =
            idx >= 0
              ? prevMsgs.map((item, i) => (i === idx ? nextMsg : item))
              : [...prevMsgs, nextMsg];
          setCachedMessages(clientCache, evt.conversationId, nextList);
          return nextList;
        });
        if (missedThreadSync) {
          void refreshActiveConversation(evt.conversationId);
        }
      }

      void loadConversations(false);
    };

    if (bridge.onChatStream) {
      return bridge.onChatStream(handleStreamPayload);
    }
    return bridge.subscribe('dictator-liberated://chat-stream', handleStreamPayload);
  }, [
    bridge,
    clientCache,
    loadConversations,
    recordSettledMessage,
    refreshActiveConversation,
    setOverlaySynced,
  ]);

  // Auto-scroll when new messages or streaming deltas arrive (if user hasn't scrolled up)
  useEffect(() => {
    const el = threadRef.current;
    if (!el || !stickToBottomRef.current) return;
    el.scrollTop = el.scrollHeight;
  }, [messages, streamingOverlay]);

  const handleThreadScroll = useCallback(() => {
    const el = threadRef.current;
    if (!el) return;
    const distanceFromBottom = el.scrollHeight - el.scrollTop - el.clientHeight;
    const nearBottom = distanceFromBottom <= 48;
    stickToBottomRef.current = nearBottom;
    setUserScrolledUp(!nearBottom);
  }, []);

  const handlePrefetchConversation = useCallback(
    (id: string) => {
      if (!bridge.hermesGetConversation) return;
      if (clientCache.messagesByConvId.has(id) || prefetchInFlightRef.current.has(id)) {
        return;
      }
      prefetchInFlightRef.current.add(id);
      void bridge
        .hermesGetConversation(id)
        .then((raw) => {
          const detail = normalizeDetail(raw);
          setCachedMessages(clientCache, id, detail.messages);
        })
        .catch(() => undefined)
        .finally(() => {
          prefetchInFlightRef.current.delete(id);
        });
    },
    [bridge, clientCache],
  );

  const handleSelectConversation = useCallback(
    async (id: string) => {
      navGenerationRef.current += 1;
      const fetchSeq = ++threadFetchSeqRef.current;
      activeConvIdRef.current = id;
      clientCache.activeConvId = id;
      setActiveConvId(id);
      setEditingHeaderTitle(false);
      setOverlaySynced(null);
      setQueuedMessages([]);
      void refreshQueuedMessages(id);
      stickToBottomRef.current = true;
      setUserScrolledUp(false);
      const cachedMsgs = clientCache.messagesByConvId.get(id);
      if (cachedMsgs) {
        setCachedMessages(clientCache, id, cachedMsgs);
        setMessages(cachedMsgs);
        setIsLoadingThread(false);
      } else {
        setMessages([]);
        setIsLoadingThread(Boolean(bridge.hermesGetConversation));
      }
      if (!bridge.hermesGetConversation) return;
      try {
        const detailRaw = await bridge.hermesGetConversation(id);
        const detail = normalizeDetail(detailRaw);
        if (activeConvIdRef.current !== id || threadFetchSeqRef.current !== fetchSeq) {
          return;
        }
        const mergedMessages = detail.messages.map((m) => {
          if (m.role !== 'assistant') return m;
          const settled = settledStreamsRef.current.get(m.id);
          if (settled) {
            return {
              ...m,
              content: settled.content.length >= m.content.length ? settled.content : m.content,
              status: settled.status,
              error: settled.error ?? m.error,
              toolInvocations:
                settled.toolInvocations && settled.toolInvocations.length > 0
                  ? settled.toolInvocations
                  : m.toolInvocations,
              reasoning: settled.reasoning ?? m.reasoning,
              thinkingDurationMs: settled.thinkingDurationMs ?? m.thinkingDurationMs,
            };
          }
          return m;
        });
        for (const m of mergedMessages) {
          if (m.role === 'assistant' && m.status !== 'streaming') {
            recordSettledMessage(m);
          }
        }
        setCachedMessages(clientCache, id, mergedMessages);
        setMessages(mergedMessages);
        const activeStreaming = mergedMessages.find((m) => m.status === 'streaming');
        if (activeStreaming && !settledStreamsRef.current.has(activeStreaming.id)) {
          setOverlaySynced({
            conversationId: id,
            messageId: activeStreaming.id,
            content: activeStreaming.content,
            model: activeStreaming.model ?? primaryModelIdRef.current,
            toolInvocations: activeStreaming.toolInvocations ?? [],
            reasoning: activeStreaming.reasoning ?? '',
            thinkingStartedAtMs: activeStreaming.createdAtMs || Date.now(),
            thinkingDurationMs: activeStreaming.thinkingDurationMs ?? null,
          });
        }
      } catch (err: unknown) {
        pushToast({
          id: `chat-load-err-${Date.now()}`,
          text: err instanceof Error ? err.message : String(err),
          tone: 'error',
        });
      } finally {
        if (activeConvIdRef.current === id) {
          setIsLoadingThread(false);
        }
      }
    },
    [bridge, clientCache, pushToast, recordSettledMessage, setOverlaySynced],
  );

  const handleNewChat = useCallback(() => {
    navGenerationRef.current += 1;
    threadFetchSeqRef.current += 1;
    activeConvIdRef.current = null;
    clientCache.activeConvId = null;
    setActiveConvId(null);
    setEditingHeaderTitle(false);
    setIsLoadingThread(false);
    setMessages([]);
    setOverlaySynced(null);
    setQueuedMessages([]);
    stickToBottomRef.current = true;
    setUserScrolledUp(false);
  }, [clientCache, setOverlaySynced]);

  const handleRenameConversation = useCallback(
    async (id: string, title: string) => {
      if (!bridge.hermesRenameConversation) return;
      const target =
        conversations.find((c) => c.id === id) ??
        clientCache.conversations?.find((c) => c.id === id);
      if (target?.channel === 'telegram') return;
      try {
        const updatedRaw = await bridge.hermesRenameConversation(id, title);
        const updated = normalizeSummary(updatedRaw);
        setConversations((prev) =>
          prev.map((c) => (c.id === id ? { ...c, title: updated.title } : c)),
        );
      } catch (err: unknown) {
        pushToast({
          id: `chat-rename-err-${Date.now()}`,
          text: err instanceof Error ? err.message : String(err),
          tone: 'error',
        });
      }
    },
    [bridge, clientCache, conversations, pushToast],
  );

  const handleDeleteConversation = useCallback(
    async (id: string) => {
      if (!bridge.hermesDeleteConversation) return;
      try {
        await bridge.hermesDeleteConversation(id);
        clientCache.messagesByConvId.delete(id);
        setConversations((prev) => {
          const next = prev.filter((c) => c.id !== id);
          clientCache.conversations = next;
          return next;
        });
        if (activeConvIdRef.current === id) {
          navGenerationRef.current += 1;
          activeConvIdRef.current = null;
          clientCache.activeConvId = null;
          setActiveConvId(null);
          setIsLoadingThread(false);
          setMessages([]);
          setOverlaySynced(null);
          setQueuedMessages([]);
        }
        pushToast({
          id: `chat-del-ok-${Date.now()}`,
          text: tFallback(tr, 'toast.chatDeleted', 'Conversation deleted'),
          tone: 'info',
        });
      } catch (err: unknown) {
        pushToast({
          id: `chat-del-err-${Date.now()}`,
          text: err instanceof Error ? err.message : String(err),
          tone: 'error',
        });
      }
    },
    [bridge, clientCache, pushToast, setOverlaySynced, tr],
  );

  const handleSelectModel = useCallback(
    (providerId: string, modelId: string) => {
      const convId = activeConvIdRef.current;
      if (!convId) {
        setDraftProviderId(providerId || null);
        setDraftModel(modelId || null);
        pushToast({
          id: `chat-model-ok-${Date.now()}`,
          text: tFallback(tr, 'chat.modelChangedForChat', 'Model for this chat: {model}', {
            model: modelId,
          }),
          tone: 'success',
        });
        return;
      }

      setConversations((prev) => {
        const next = prev.map((c) =>
          c.id === convId
            ? { ...c, model: modelId, providerId: providerId || c.providerId || null }
            : c,
        );
        clientCache.conversations = next;
        return next;
      });

      if (bridge.hermesSetConversationModel) {
        void bridge
          .hermesSetConversationModel(convId, providerId, modelId)
          .then((raw) => {
            const updated = normalizeSummary(raw);
            setConversations((prev) => {
              const next = prev.map((c) => (c.id === updated.id ? updated : c));
              clientCache.conversations = next;
              return next;
            });
            pushToast({
              id: `chat-model-ok-${Date.now()}`,
              text: tFallback(tr, 'chat.modelChangedForChat', 'Model for this chat: {model}', {
                model: modelId,
              }),
              tone: 'success',
            });
          })
          .catch((err: unknown) => {
            pushToast({
              id: `chat-model-err-${Date.now()}`,
              text: err instanceof Error ? err.message : String(err),
              tone: 'error',
            });
          });
      } else {
        pushToast({
          id: `chat-model-ok-${Date.now()}`,
          text: tFallback(tr, 'chat.modelChangedForChat', 'Model for this chat: {model}', {
            model: modelId,
          }),
          tone: 'success',
        });
      }
    },
    [bridge, clientCache, pushToast, tr],
  );

  const handleSelectEffort = useCallback(
    (effort: ReasoningEffort) =>
      runAction((b) => b.setModelConfig({ reasoningEffort: effort }))
        .then(() => {
          pushToast({
            id: `effort-ok-${Date.now()}`,
            text: tFallback(tr, 'toast.settingApplied', 'Setting applied'),
            tone: 'success',
          });
        })
        .catch((err: unknown) => {
          const msg = err instanceof Error ? err.message : String(err);
          pushToast({
            id: `effort-err-${Date.now()}`,
            text: msg,
            tone: 'error',
          });
          throw err;
        }),
    [pushToast, runAction, tr],
  );

  const sendPrompt = useCallback(
    async (prompt: string, attachments: readonly HermesChatAttachmentInput[] = []) => {
      const clean = prompt.trim();
      if (!clean && attachments.length === 0) return;

      const currentTargetId = activeConvIdRef.current;
      const isCurrentlyStreaming = Boolean(
        currentTargetId &&
        streamingOverlayRef.current &&
        streamingOverlayRef.current.conversationId === currentTargetId,
      );

      // Intercept slash commands first when applicable (only when idle)
      if (
        !isCurrentlyStreaming &&
        clean.startsWith('/') &&
        attachments.length === 0 &&
        bridge.hermesExecuteSlashCommand
      ) {
        try {
          const res = await bridge.hermesExecuteSlashCommand(activeConvIdRef.current, clean);
          if (res.handled && res.action !== 'forward_to_agent') {
            if (res.action === 'new_chat' && res.conversation) {
              const created = normalizeDetail(res.conversation);
              navGenerationRef.current += 1;
              activeConvIdRef.current = created.summary.id;
              clientCache.activeConvId = created.summary.id;
              setCachedMessages(clientCache, created.summary.id, created.messages);
              setActiveConvId(created.summary.id);
              setMessages(created.messages);
              setOverlaySynced(null);
              setConversations((prev) => {
                const next = [
                  created.summary,
                  ...prev.filter((c) => c.id !== created.summary.id),
                ];
                clientCache.conversations = next;
                return next;
              });
            } else if (res.action === 'clear_chat') {
              if (activeConvIdRef.current) {
                setCachedMessages(clientCache, activeConvIdRef.current, []);
              }
              setMessages([]);
              setOverlaySynced(null);
              void loadConversations(false);
              if (res.error) {
                pushToast({
                  id: `slash-err-${Date.now()}`,
                  text: res.error,
                  tone: 'error',
                });
              }
              return;
            } else if (res.action === 'title_updated' && res.conversation) {
              const updated = normalizeDetail(res.conversation);
              setConversations((prev) => {
                const next = prev.map((c) =>
                  c.id === updated.summary.id ? updated.summary : c,
                );
                clientCache.conversations = next;
                return next;
              });
            } else if (res.action === 'model_updated') {
              void runAction((b) => b.getSnapshot());
            }
            if (res.error) {
              pushToast({
                id: `slash-err-${Date.now()}`,
                text: res.error,
                tone: 'error',
              });
            } else if (res.replyText) {
              const replyText = res.replyText;
              const nowMs = Date.now();
              const targetConvId = activeConvIdRef.current;
              setMessages((prev) => {
                const nextMessages = [
                  ...prev,
                  {
                    id: `slash-u-${nowMs}`,
                    role: 'user' as const,
                    content: clean,
                    createdAtMs: nowMs,
                    status: 'complete' as const,
                  },
                  {
                    id: `slash-r-${nowMs + 1}`,
                    role: 'assistant' as const,
                    content: replyText,
                    createdAtMs: nowMs + 1,
                    model: snapshot.models.primaryModelId || null,
                    status: 'complete' as const,
                  },
                ];
                if (targetConvId) {
                  setCachedMessages(clientCache, targetConvId, nextMessages);
                }
                return nextMessages;
              });
            }
            return;
          }
        } catch (err: unknown) {
          pushToast({
            id: `slash-exec-err-${Date.now()}`,
            text: err instanceof Error ? err.message : String(err),
            tone: 'error',
          });
          return;
        }
      }

      if (!isChatReady) {
        setExternalDraft(clean);
        pushToast({
          id: `chat-not-ready-${Date.now()}`,
          text: !isVmReady
            ? tFallback(tr, 'chat.status.computerStopped', 'Start the virtual computer to chat.')
            : tFallback(tr, 'chat.action.configureModel', 'Configure an AI model first.'),
          tone: 'warning',
        });
        return;
      }

      if (!bridge.hermesSendMessage) return;
      if (!activeConvIdRef.current && creatingConvRef.current) return;

      // When a turn is already streaming in this conversation, enqueue follow-up via Hermes
      // without clobbering the active streaming overlay or appending an optimistic turn yet.
      if (isCurrentlyStreaming && currentTargetId) {
        try {
          const detailRaw =
            attachments.length > 0
              ? await bridge.hermesSendMessage(currentTargetId, clean, attachments)
              : await bridge.hermesSendMessage(currentTargetId, clean);
          const detail = normalizeDetail(detailRaw);
          if (detail.queued) {
            void refreshQueuedMessages(currentTargetId);
            return;
          }
          void refreshActiveConversation(currentTargetId);
          void loadConversations(false);
          return;
        } catch (err: unknown) {
          pushToast({
            id: `chat-queue-err-${Date.now()}`,
            text: err instanceof Error ? err.message : String(err),
            tone: 'error',
          });
          return;
        }
      }

      stickToBottomRef.current = true;
      setUserScrolledUp(false);

      const nowMs = Date.now();
      const tempUserId = `temp-u-${nowMs}`;
      const tempAssistantId = `temp-a-${nowMs + 1}`;
      const optimisticAttachments: HermesChatAttachmentSummary[] = attachments.map((att) => ({
        id: att.id,
        name: att.name,
        mimeType: att.mimeType,
        sizeBytes: att.sizeBytes,
        kind: att.kind,
        previewDataUrl: att.previewDataUrl ?? null,
      }));
      const isCompactCommand = /^\/compact(?:\s|$)/i.test(clean);
      const optimisticTools: readonly HermesToolInvocation[] = isCompactCommand
        ? [
            {
              id: 'compact-optimistic',
              toolName: 'context_compact',
              displayName: tFallback(tr, 'chat.contextCompaction', 'Context Compaction'),
              source: 'dictator_liberated_mcp',
              mcpServer: 'dictator_liberated_host_bridge',
              status: 'running',
              startedAtMs: nowMs,
            },
          ]
        : [];
      const optimisticUserMessage: NormalizedMessage = {
        id: tempUserId,
        role: 'user',
        content: clean,
        createdAtMs: nowMs,
        status: 'complete',
        ...(optimisticAttachments.length > 0 ? { attachments: optimisticAttachments } : {}),
      };

      let targetId = activeConvIdRef.current;
      const resolvedModelId =
        (targetId ? conversations.find((c) => c.id === targetId)?.model : draftModelRef.current) ||
        snapshot.models.primaryModelId;
      const resolvedProviderId =
        (targetId
          ? conversations.find((c) => c.id === targetId)?.providerId
          : draftProviderIdRef.current) || snapshot.models.activeProviderId;
      let sendEpoch = 0;
      try {
        if (!targetId) {
          if (!bridge.hermesCreateConversation) return;
          creatingConvRef.current = true;
          threadFetchSeqRef.current += 1;
          const tempConvId = `temp-conv-${nowMs}`;
          const previewTitle = clean.length > 48 ? `${clean.slice(0, 48).trimEnd()}…` : clean;
          const optimisticSummary: NormalizedSummary = {
            id: tempConvId,
            title: previewTitle || tFallback(tr, 'chat.newChat', 'New chat'),
            channel: 'desktop',
            createdAtMs: nowMs,
            updatedAtMs: nowMs,
            messageCount: 1,
            lastMessagePreview: clean.slice(0, 140),
            model: resolvedModelId,
            providerId: resolvedProviderId,
            workingDir: draftWorkingDirRef.current ?? null,
          };

          setConversations((prev) => {
            const next = [optimisticSummary, ...prev.filter((c) => c.id !== tempConvId)];
            clientCache.conversations = next;
            return next;
          });
          activeConvIdRef.current = tempConvId;
          clientCache.activeConvId = tempConvId;
          setActiveConvId(tempConvId);
          setMessages([optimisticUserMessage]);
          setOverlaySynced({
            conversationId: tempConvId,
            messageId: tempAssistantId,
            content: '',
            model: resolvedModelId,
            toolInvocations: optimisticTools,
            reasoning: '',
            thinkingStartedAtMs: nowMs,
            thinkingDurationMs: null,
          });

          try {
            const createdRaw = await bridge.hermesCreateConversation(null, 'desktop', {
              model: draftModelRef.current ?? null,
              providerId: draftProviderIdRef.current ?? null,
            });
            const created = normalizeDetail(createdRaw);
            targetId = created.summary.id;
            let createdSummary = created.summary;
            const pendingModel = draftModelRef.current;
            const pendingProvider = draftProviderIdRef.current;
            if (pendingModel && bridge.hermesSetConversationModel) {
              try {
                const modRaw = await bridge.hermesSetConversationModel(
                  targetId,
                  pendingProvider ?? snapshot.models.activeProviderId ?? '',
                  pendingModel,
                );
                createdSummary = normalizeSummary(modRaw);
              } catch {
                // Non-fatal; keep created summary
              }
            }
            const pendingWorkdir = draftWorkingDirRef.current;
            if (pendingWorkdir && bridge.hermesSetConversationWorkdir) {
              try {
                const wdRaw = await bridge.hermesSetConversationWorkdir(targetId, pendingWorkdir);
                createdSummary = normalizeSummary(wdRaw);
              } catch {
                // Non-fatal if VM isn't ready yet; keep created summary
              }
            }
            setConversations((prev) => {
              const next = [
                createdSummary,
                ...prev.filter((c) => c.id !== tempConvId && c.id !== createdSummary.id),
              ];
              clientCache.conversations = next;
              return next;
            });
            if (activeConvIdRef.current !== tempConvId && activeConvIdRef.current !== targetId) {
              return;
            }
            threadFetchSeqRef.current += 1;
            activeConvIdRef.current = targetId;
            clientCache.activeConvId = targetId;
            setActiveConvId(targetId);
            const prevOverlay = streamingOverlayRef.current;
            setOverlaySynced({
              conversationId: targetId,
              messageId: prevOverlay?.messageId ?? tempAssistantId,
              content: prevOverlay?.content ?? '',
              model: prevOverlay?.model ?? snapshot.models.primaryModelId,
              toolInvocations: prevOverlay?.toolInvocations ?? optimisticTools,
              reasoning: prevOverlay?.reasoning ?? '',
              thinkingStartedAtMs: prevOverlay?.thinkingStartedAtMs ?? nowMs,
              thinkingDurationMs: prevOverlay?.thinkingDurationMs ?? null,
            });
          } catch (createErr: unknown) {
            setConversations((prev) => {
              const next = prev.filter((c) => c.id !== tempConvId);
              clientCache.conversations = next;
              return next;
            });
            if (activeConvIdRef.current === tempConvId) {
              activeConvIdRef.current = null;
              clientCache.activeConvId = null;
              setActiveConvId(null);
              setMessages([]);
              setOverlaySynced(null);
              setExternalDraft(clean);
            }
            const errMsg = createErr instanceof Error ? createErr.message : String(createErr);
            pushToast({
              id: `chat-create-err-${Date.now()}`,
              text: errMsg,
              tone: 'error',
            });
            return;
          } finally {
            creatingConvRef.current = false;
          }
        } else if (activeConvIdRef.current === targetId) {
          setMessages((prev) => [...prev, optimisticUserMessage]);
          setOverlaySynced({
            conversationId: targetId,
            messageId: tempAssistantId,
            content: '',
            model: resolvedModelId,
            toolInvocations: optimisticTools,
            reasoning: '',
            thinkingStartedAtMs: nowMs,
            thinkingDurationMs: null,
          });
        }

        sendEpochSeqRef.current += 1;
        sendEpoch = sendEpochSeqRef.current;
        activeSendEpochByConvRef.current.set(targetId, sendEpoch);

        const modelOpts = {
          model: resolvedModelId || null,
          providerId: resolvedProviderId || null,
        };
        const detailRaw =
          attachments.length > 0
            ? await bridge.hermesSendMessage(targetId, clean, attachments, modelOpts)
            : await bridge.hermesSendMessage(targetId, clean, undefined, modelOpts);
        const detail = normalizeDetail(detailRaw);

        setConversations((prev) => {
          const exists = prev.some((c) => c.id === detail.summary.id);
          if (exists) {
            return prev.map((c) => (c.id === detail.summary.id ? detail.summary : c));
          }
          return [detail.summary, ...prev];
        });

        if (activeConvIdRef.current === targetId) {
          const curOverlay = streamingOverlayRef.current;
          const newerTurnStreaming = Boolean(
            curOverlay &&
            curOverlay.conversationId === targetId &&
            !curOverlay.messageId.startsWith('temp-') &&
            !detail.messages.some((m) => m.id === curOverlay.messageId),
          );
          if (newerTurnStreaming) {
            void refreshActiveConversation(targetId);
          } else {
          threadFetchSeqRef.current += 1;
          const epochSettledStatus = settledEpochsRef.current.get(sendEpoch);
          const mergedMessages = detail.messages.map((m) => {
            if (m.role !== 'assistant') return m;
            const settled = settledStreamsRef.current.get(m.id);
            if (settled) {
              return {
                ...m,
                content: settled.content.length >= m.content.length ? settled.content : m.content,
                status: settled.status,
                error: settled.error ?? m.error,
                toolInvocations:
                  settled.toolInvocations && settled.toolInvocations.length > 0
                    ? settled.toolInvocations
                    : m.toolInvocations,
              };
            }
            if (m.status === 'streaming' && epochSettledStatus) {
              return {
                ...m,
                status: epochSettledStatus,
              };
            }
            return m;
          });

          for (const m of mergedMessages) {
            if (m.role === 'assistant' && m.status !== 'streaming') {
              recordSettledMessage(m);
            }
          }

          const streamingMsg = mergedMessages.find((m) => m.status === 'streaming');
          const alreadySettled =
            epochSettledStatus !== undefined ||
            (streamingMsg ? settledStreamsRef.current.has(streamingMsg.id) : false);

          setMessages(mergedMessages);
          setCachedMessages(clientCache, targetId, mergedMessages);
          if (!streamingMsg || alreadySettled) {
            setOverlaySynced(null);
          } else {
            const prevOverlay = streamingOverlayRef.current;
            setOverlaySynced({
              conversationId: targetId,
              messageId: streamingMsg.id,
              content:
                prevOverlay &&
                prevOverlay.conversationId === targetId &&
                prevOverlay.content.length > streamingMsg.content.length
                  ? prevOverlay.content
                  : streamingMsg.content,
              model: streamingMsg.model ?? snapshot.models.primaryModelId,
              toolInvocations:
                prevOverlay && prevOverlay.conversationId === targetId && prevOverlay.toolInvocations.length > 0
                  ? prevOverlay.toolInvocations
                  : streamingMsg.toolInvocations ?? [],
              reasoning:
                prevOverlay && prevOverlay.conversationId === targetId && prevOverlay.reasoning.length > 0
                  ? prevOverlay.reasoning
                  : streamingMsg.reasoning ?? '',
              thinkingStartedAtMs:
                prevOverlay && prevOverlay.conversationId === targetId
                  ? prevOverlay.thinkingStartedAtMs
                  : streamingMsg.createdAtMs || Date.now(),
              thinkingDurationMs:
                prevOverlay && prevOverlay.conversationId === targetId
                  ? prevOverlay.thinkingDurationMs
                  : streamingMsg.thinkingDurationMs ?? null,
            });
          }
          }
        }
      } catch (err: unknown) {
        const msg = err instanceof Error ? err.message : String(err);
        pushToast({
          id: `chat-send-err-${Date.now()}`,
          text: msg,
          tone: 'error',
        });
        if (targetId === null || activeConvIdRef.current === targetId) {
          setOverlaySynced(null);
          setMessages((prev) => [
            ...prev,
            {
              id: `err-${Date.now()}`,
              role: 'assistant',
              content: '',
              createdAtMs: Date.now(),
              status: 'error',
              error: msg,
            },
          ]);
        }
      }
    },
    [
      bridge,
      clientCache,
      isChatReady,
      isVmReady,
      loadConversations,
      pushToast,
      recordSettledMessage,
      refreshActiveConversation,
      refreshQueuedMessages,
      runAction,
      setOverlaySynced,
      snapshot.models.primaryModelId,
      tr,
    ],
  );

  const handleStopStreaming = useCallback(() => {
    const id = activeConvIdRef.current;
    if (!id || !bridge.hermesCancelMessage) return;
    void bridge.hermesCancelMessage(id).catch(() => undefined);
  }, [bridge]);

  const handleRemoveQueuedMessage = useCallback(
    (queueId: string) => {
      const id = activeConvIdRef.current;
      if (!id || !bridge.hermesRemoveQueuedMessage) return;
      void bridge
        .hermesRemoveQueuedMessage(id, queueId)
        .then((items) => {
          if (activeConvIdRef.current === id) {
            setQueuedMessages(items);
          }
        })
        .catch(() => undefined);
    },
    [bridge],
  );

  const handleClearQueuedMessages = useCallback(() => {
    const id = activeConvIdRef.current;
    if (!id || !bridge.hermesClearQueuedMessages) return;
    void bridge
      .hermesClearQueuedMessages(id)
      .then((items) => {
        if (activeConvIdRef.current === id) {
          setQueuedMessages(items);
        }
      })
      .catch(() => undefined);
  }, [bridge]);

  const handleDrainQueuedMessages = useCallback(
    (queueId?: string) => {
      const id = activeConvIdRef.current;
      if (!id || !bridge.hermesDrainQueuedMessages) return;
      void bridge
        .hermesDrainQueuedMessages(id, queueId ?? null)
        .then((items) => {
          if (activeConvIdRef.current === id) {
            setQueuedMessages(items);
          }
        })
        .catch((err: unknown) => {
          pushToast({
            id: `chat-drain-err-${Date.now()}`,
            text: err instanceof Error ? err.message : String(err),
            tone: 'error',
          });
        });
    },
    [bridge, pushToast],
  );

  const handleOpenUrl = useCallback(
    (url: string) => {
      void bridge.openExternalUrl(url).catch(() => undefined);
    },
    [bridge],
  );

  const handleStartComputer = useCallback(() => {
    const actionPromise =
      snapshot.vm.phase === 'NotProvisioned' || snapshot.vm.phase === 'Failed'
        ? runAction((b) => b.startProvisioning())
        : runAction((b) => b.startVm());
    void actionPromise.catch((err: unknown) => {
      pushToast({
        id: `chat-vm-err-${Date.now()}`,
        text: err instanceof Error ? err.message : String(err),
        tone: 'error',
      });
    });
  }, [pushToast, runAction, snapshot.vm.phase]);

  const activeConversation = useMemo(
    () => conversations.find((c) => c.id === activeConvId) ?? null,
    [conversations, activeConvId],
  );

  const [draftWorkingDir, setDraftWorkingDir] = useState<string | null>(null);
  const draftWorkingDirRef = useRef<string | null>(null);
  draftWorkingDirRef.current = draftWorkingDir;
  const activeWorkingDir = activeConvId ? (activeConversation?.workingDir ?? null) : draftWorkingDir;

  const [draftModel, setDraftModel] = useState<string | null>(null);
  const [draftProviderId, setDraftProviderId] = useState<string | null>(null);
  const draftModelRef = useRef<string | null>(null);
  const draftProviderIdRef = useRef<string | null>(null);
  draftModelRef.current = draftModel;
  draftProviderIdRef.current = draftProviderId;

  const effectiveModelId =
    (activeConvId ? activeConversation?.model : draftModel) || snapshot.models.primaryModelId;
  const effectiveProviderId =
    (activeConvId ? activeConversation?.providerId : draftProviderId) ||
    snapshot.models.activeProviderId;
  const speechAvailable =
    snapshot.vm.phase === 'Ready' && snapshot.dictation.whisperInstalled;

  const handleSelectWorkingDir = useCallback(
    (nextDir: string | null) => {
      if (!activeConvId) {
        setDraftWorkingDir(nextDir);
        return;
      }
      const prevDir = activeConversation?.workingDir ?? null;
      const hadMessages = (activeConversation?.messageCount ?? 0) > 0 || messages.length > 0;
      const changed = prevDir !== nextDir;
      setConversations((prev) =>
        prev.map((c) => (c.id === activeConvId ? { ...c, workingDir: nextDir } : c)),
      );
      if (bridge.hermesSetConversationWorkdir) {
        void bridge
          .hermesSetConversationWorkdir(activeConvId, nextDir)
          .then((raw) => {
            const updated = normalizeSummary(raw);
            setConversations((prev) =>
              prev.map((c) => (c.id === updated.id ? updated : c)),
            );
            if (changed && hadMessages) {
              const targetLabel = nextDir || '/home/dictator-liberated';
              const isRuLocale = snapshot.locale === 'ru';
              pushToast({
                id: `workdir-fork-${Date.now()}`,
                text: isRuLocale
                  ? `Сессия Hermes ответвлена (/fork) и перенесена в ${targetLabel}`
                  : `Hermes session forked & moved to ${targetLabel}`,
                tone: 'info',
              });
            }
          })
          .catch((err: unknown) => {
            pushToast({
              id: `workdir-err-${Date.now()}`,
              text: err instanceof Error ? err.message : String(err),
              tone: 'error',
            });
          });
      }
    },
    [activeConvId, activeConversation?.messageCount, activeConversation?.workingDir, bridge, messages.length, pushToast, snapshot.locale],
  );

  const starterCards = useMemo(
    () => [
      {
        id: 's1',
        icon: <TelegramPaperPlaneIcon size={15} />,
        title: tFallback(tr, 'chat.starter1Title', 'Summarize today’s messages'),
        prompt: tFallback(
          tr,
          'chat.starter1Prompt',
          'Summarize my unread Telegram messages and highlight anything urgent.',
        ),
      },
      {
        id: 's2',
        icon: <CalendarIcon size={15} />,
        title: tFallback(tr, 'chat.starter2Title', 'Check my schedule'),
        prompt: tFallback(
          tr,
          'chat.starter2Prompt',
          'Check today’s events and help me plan my top priorities.',
        ),
      },
      {
        id: 's3',
        icon: <CodeIcon size={15} />,
        title: tFallback(tr, 'chat.starter3Title', 'Explore files & code'),
        prompt: tFallback(
          tr,
          'chat.starter3Prompt',
          'Inspect my current project directory and summarize recent changes.',
        ),
      },
      {
        id: 's4',
        icon: <DocumentIcon size={15} />,
        title: tFallback(tr, 'chat.starter4Title', 'Draft a quick reply'),
        prompt: tFallback(
          tr,
          'chat.starter4Prompt',
          'Help me write a clear, concise reply to a colleague.',
        ),
      },
    ],
    [tr],
  );

  const railLabels = useMemo(
    () => ({
      newChat: tFallback(tr, 'chat.newChat', 'New chat'),
      searchPlaceholder: tFallback(tr, 'chat.searchPlaceholder', 'Search chats…'),
      clear: tFallback(tr, 'common.clear', 'Clear'),
      noResults: tFallback(tr, 'chat.noMatchingChats', 'No chats match your search.'),
      rename: tFallback(tr, 'chat.action.rename', 'Rename'),
      delete: tFallback(tr, 'chat.action.delete', 'Delete'),
      cancel: tFallback(tr, 'chat.action.cancel', 'Cancel'),
      confirmDelete: `${tFallback(tr, 'chat.action.delete', 'Delete')}?`,
      desktopChannel: tFallback(tr, 'chat.channel.desktop', 'VM'),
      telegramChannel: tFallback(tr, 'chat.channel.telegram', 'Telegram'),
      filterAll: tFallback(tr, 'chat.filter.all', 'All'),
      filterDesktop: tFallback(tr, 'chat.filter.desktop', 'VM'),
      filterTelegram: tFallback(tr, 'chat.filter.telegram', 'Telegram'),
      collapseSidebar: tFallback(tr, 'chat.sidebar.collapse', 'Collapse chats sidebar'),
      expandSidebar: tFallback(tr, 'chat.sidebar.expand', 'Expand chats sidebar'),
      groupToday: tFallback(tr, 'chat.group.today', 'Today'),
      groupYesterday: tFallback(tr, 'chat.group.yesterday', 'Yesterday'),
      groupPrevious7Days: tFallback(tr, 'chat.group.previous7Days', 'Previous 7 days'),
      groupOlder: tFallback(tr, 'chat.group.older', 'Older'),
    }),
    [tr],
  );

  const toolLabels = useMemo(
    () => ({
      dictatorLiberatedMcp: tFallback(tr, 'chat.tool.dictatorLiberatedMcp', 'Dictator MCP'),
      standardTool: tFallback(tr, 'chat.tool.standard', 'Tool'),
      running: tFallback(tr, 'chat.tool.running', 'Running…'),
      awaitingApproval: tFallback(tr, 'chat.tool.awaitingApproval', 'Awaiting approval'),
      completed: tFallback(tr, 'chat.tool.completed', 'Done'),
      error: tFallback(tr, 'chat.tool.error', 'Failed'),
    }),
    [tr],
  );

  const copyLabel = tFallback(tr, 'chat.action.copy', 'Copy');
  const copiedLabel = tFallback(tr, 'chat.action.copied', 'Copied');
  const regenerateLabel = tFallback(tr, 'chat.action.regenerate', 'Regenerate');
  const retryLabel = tFallback(tr, 'common.retry', 'Retry');
  const stoppedLabel = tFallback(tr, 'chat.action.stop', 'Stopped');

  const isStreaming =
    streamingOverlay !== null && streamingOverlay.conversationId === activeConvId;

  const displayedMessages = useMemo(() => {
    if (!streamingOverlay || streamingOverlay.conversationId !== activeConvId) {
      return messages;
    }
    const existingIdx = messages.findIndex(
      (m) => m.id === streamingOverlay.messageId || m.status === 'streaming',
    );
    const existing = existingIdx >= 0 ? messages[existingIdx] : undefined;
    const mergedTools =
      streamingOverlay.toolInvocations.length > 0
        ? streamingOverlay.toolInvocations
        : existing?.toolInvocations;
    const liveMsg: NormalizedMessage = {
      id: streamingOverlay.messageId,
      role: 'assistant',
      content: streamingOverlay.content,
      createdAtMs: existing?.createdAtMs ?? Date.now(),
      model: streamingOverlay.model ?? snapshot.models.primaryModelId,
      status: 'streaming',
      error: null,
      ...(mergedTools && mergedTools.length > 0 ? { toolInvocations: mergedTools } : {}),
      ...(streamingOverlay.reasoning ? { reasoning: streamingOverlay.reasoning } : {}),
      thinkingStartedAtMs: streamingOverlay.thinkingStartedAtMs,
      ...(streamingOverlay.thinkingDurationMs !== null
        ? { thinkingDurationMs: streamingOverlay.thinkingDurationMs }
        : {}),
    };
    if (existingIdx >= 0) {
      const next = [...messages];
      next[existingIdx] = liveMsg;
      return next;
    }
    return [...messages, liveMsg];
  }, [messages, streamingOverlay, activeConvId, snapshot.models.primaryModelId]);

  const latestAssistantIdx = useMemo(() => {
    for (let i = displayedMessages.length - 1; i >= 0; i -= 1) {
      if (displayedMessages[i]?.role === 'assistant') return i;
    }
    return -1;
  }, [displayedMessages]);

  const lastUserPromptForRegenerate = useMemo(() => {
    for (let i = displayedMessages.length - 1; i >= 0; i -= 1) {
      const msg = displayedMessages[i];
      if (msg?.role === 'user' && msg.content.trim()) {
        return msg.content;
      }
    }
    return null;
  }, [displayedMessages]);

  const handleRegenerate = useCallback(() => {
    if (lastUserPromptForRegenerate && !isStreaming) {
      void sendPrompt(lastUserPromptForRegenerate);
    }
  }, [lastUserPromptForRegenerate, isStreaming, sendPrompt]);

  const handleStreamAdvance = useCallback(() => {
    const el = threadRef.current;
    if (el && stickToBottomRef.current) {
      el.scrollTop = el.scrollHeight;
    }
  }, []);

  const consumeExternalDraft = useCallback(() => {
    setExternalDraft(null);
  }, []);

  const consumeExternalFiles = useCallback(() => {
    setPendingDroppedFiles(null);
  }, []);

  const consumeExternalAttachments = useCallback(() => {
    setPendingDroppedAttachments(null);
  }, []);

  // Native Tauri v2 OS file drag-and-drop listener (Linux WebKitGTK + Windows WebView2)
  useEffect(() => {
    if (!isTauriRuntime()) return undefined;
    let disposed = false;
    let unlisten: (() => void) | null = null;

    void import('@tauri-apps/api/webview')
      .then(({ getCurrentWebview }) =>
        getCurrentWebview().onDragDropEvent((event) => {
          if (disposed) return;
          const payload = event.payload;
          if (payload.type === 'enter') {
            const names = payload.paths.map(extractBasename);
            setDragOverlay({
              active: true,
              fileCount: names.length,
              fileNames: names.slice(0, 3),
              hasImages: names.some(isImageFileName),
            });
          } else if (payload.type === 'over') {
            setDragOverlay((prev) => (prev.active ? prev : { ...prev, active: true }));
          } else if (payload.type === 'leave') {
            setDragOverlay(EMPTY_DRAG_OVERLAY);
          } else {
            setDragOverlay(EMPTY_DRAG_OVERLAY);
            if (payload.paths.length > 0 && bridge.hermesReadDroppedAttachments) {
              void bridge
                .hermesReadDroppedAttachments(payload.paths)
                .then((items) => {
                  if (!disposed && items.length > 0) {
                    setPendingDroppedAttachments(items);
                  }
                })
                .catch((err: unknown) => {
                  if (disposed) return;
                  pushToast({
                    id: `chat-drop-err-${Date.now()}`,
                    text: err instanceof Error ? err.message : String(err),
                    tone: 'warning',
                  });
                });
            }
          }
        }),
      )
      .then((fn) => {
        if (disposed) {
          fn();
        } else {
          unlisten = fn;
        }
      })
      .catch(() => undefined);

    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [bridge, pushToast]);

  // Clear stuck HTML5 drag overlay if user cancels drag outside browser window
  useEffect(() => {
    if (!dragOverlay.active || isTauriRuntime()) return undefined;
    const clear = () => {
      dragDepthRef.current = 0;
      setDragOverlay(EMPTY_DRAG_OVERLAY);
    };
    window.addEventListener('dragend', clear);
    window.addEventListener('blur', clear);
    return () => {
      window.removeEventListener('dragend', clear);
      window.removeEventListener('blur', clear);
    };
  }, [dragOverlay.active]);

  const handleMainDragEnter = useCallback((e: DragEvent<HTMLDivElement>) => {
    if (!e.dataTransfer.types.includes('Files')) return;
    e.preventDefault();
    dragDepthRef.current += 1;
    const items = Array.from(e.dataTransfer.items).filter((it) => it.kind === 'file');
    const hasImages = items.some((it) => it.type.startsWith('image/'));
    setDragOverlay({
      active: true,
      fileCount: items.length,
      fileNames: [],
      hasImages,
    });
  }, []);

  const handleMainDragOver = useCallback((e: DragEvent<HTMLDivElement>) => {
    if (!e.dataTransfer.types.includes('Files')) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = 'copy';
    setDragOverlay((prev) => (prev.active ? prev : { ...prev, active: true }));
  }, []);

  const handleMainDragLeave = useCallback((e: DragEvent<HTMLDivElement>) => {
    if (!e.dataTransfer.types.includes('Files')) return;
    dragDepthRef.current = Math.max(0, dragDepthRef.current - 1);
    if (dragDepthRef.current === 0) {
      setDragOverlay(EMPTY_DRAG_OVERLAY);
    }
  }, []);

  const handleMainDrop = useCallback((e: DragEvent<HTMLDivElement>) => {
    dragDepthRef.current = 0;
    setDragOverlay(EMPTY_DRAG_OVERLAY);
    if (e.dataTransfer.files.length > 0) {
      e.preventDefault();
      setPendingDroppedFiles(Array.from(e.dataTransfer.files));
    }
  }, []);

  const showThreadSkeleton =
    (isLoadingConversations && conversations.length === 0) ||
    (isLoadingThread && displayedMessages.length === 0);
  const showEmptyWorkspace = displayedMessages.length === 0 && !showThreadSkeleton;

  useEffect(() => {
    if (!isDesktopAvailable && vncPaneOpen) {
      setVncPaneOpen(false);
    }
  }, [isDesktopAvailable, vncPaneOpen]);

  useEffect(() => {
    if (vncPaneOpen && isDesktopAvailable && !snapshot.vm.desktopWsBridgeUrl) {
      void bridge.attachDesktopViewport?.()?.catch(() => undefined);
    }
  }, [vncPaneOpen, isDesktopAvailable, snapshot.vm.desktopWsBridgeUrl, bridge]);

  const vncResizeCleanupRef = useRef<(() => void) | null>(null);

  const handleToggleVncPane = useCallback(() => {
    const next = !vncPaneOpen;
    const shellWidth =
      shellRef.current?.getBoundingClientRect().width ||
      (typeof window !== 'undefined' && window.innerWidth > 0 ? window.innerWidth : 0);
    if (next && shellWidth > 0 && shellWidth < 1320) {
      setRailOpen(false);
    }
    setVncPaneOpen(next);
  }, [vncPaneOpen]);

  const handleVncResizerPointerDown = useCallback(
    (e: ReactPointerEvent<HTMLDivElement>) => {
      if (e.button !== 0 && e.pointerType === 'mouse') return;
      e.preventDefault();
      vncResizeCleanupRef.current?.();
      const resizerEl = e.currentTarget;
      const pointerId = e.pointerId;
      const startX = e.clientX;
      const startWidth = vncPaneWidth;
      const isRtl = dir === 'rtl';

      if (typeof resizerEl.setPointerCapture === 'function') {
        try {
          resizerEl.setPointerCapture(pointerId);
        } catch {
          // ignore unsupported pointer capture
        }
      }
      setVncResizing(true);

      const handleMove = (ev: PointerEvent) => {
        const shellWidth =
          shellRef.current?.getBoundingClientRect().width ||
          (typeof window !== 'undefined' && window.innerWidth > 0 ? window.innerWidth : 1280);
        const maxWidth = Math.max(340, Math.floor(shellWidth * 0.65));
        const delta = isRtl ? ev.clientX - startX : startX - ev.clientX;
        const clamped = Math.max(340, Math.min(maxWidth, Math.round(startWidth + delta)));
        setVncPaneWidth(clamped);
      };

      const cleanup = () => {
        setVncResizing(false);
        window.removeEventListener('pointermove', handleMove);
        window.removeEventListener('pointerup', cleanup);
        window.removeEventListener('pointercancel', cleanup);
        if (
          typeof resizerEl.hasPointerCapture === 'function' &&
          resizerEl.hasPointerCapture(pointerId)
        ) {
          try {
            resizerEl.releasePointerCapture(pointerId);
          } catch {
            // ignore
          }
        }
        if (vncResizeCleanupRef.current === cleanup) {
          vncResizeCleanupRef.current = null;
        }
      };

      vncResizeCleanupRef.current = cleanup;
      window.addEventListener('pointermove', handleMove);
      window.addEventListener('pointerup', cleanup);
      window.addEventListener('pointercancel', cleanup);
    },
    [dir, vncPaneWidth],
  );

  const showVncPane = vncPaneOpen && isDesktopAvailable;

  useEffect(() => {
    return () => {
      vncResizeCleanupRef.current?.();
      vncResizeCleanupRef.current = null;
    };
  }, []);

  useEffect(() => {
    if (!showVncPane) {
      vncResizeCleanupRef.current?.();
      vncResizeCleanupRef.current = null;
    }
  }, [showVncPane]);

  useEffect(() => {
    if (!railOpen || !showVncPane) return undefined;
    const collapseIfNarrow = () => {
      const shellWidth =
        shellRef.current?.getBoundingClientRect().width ||
        (typeof window !== 'undefined' && window.innerWidth > 0 ? window.innerWidth : 0);
      if (shellWidth > 0 && shellWidth < 1100) {
        setRailOpen(false);
      }
    };
    collapseIfNarrow();
    if (typeof ResizeObserver !== 'undefined' && shellRef.current) {
      const observer = new ResizeObserver(() => {
        collapseIfNarrow();
      });
      observer.observe(shellRef.current);
      return () => {
        observer.disconnect();
      };
    }
    if (typeof window !== 'undefined') {
      window.addEventListener('resize', collapseIfNarrow);
      return () => {
        window.removeEventListener('resize', collapseIfNarrow);
      };
    }
    return undefined;
  }, [railOpen, showVncPane]);
  const isRuLocale = snapshot.locale === 'ru';
  const vncStatusLabel =
    vncStatus === 'connected'
      ? isRuLocale
        ? 'Онлайн'
        : 'Online'
      : vncStatus === 'connecting'
        ? isRuLocale
          ? 'Подключение…'
          : 'Connecting…'
        : isRuLocale
          ? 'Отключено'
          : 'Offline';
  const vncStatusTone =
    vncStatus === 'connected'
      ? 'is-online'
      : vncStatus === 'connecting'
        ? 'is-connecting'
        : 'is-offline';

  return (
    <div className="sen-chat-screen" dir={dir} data-testid="chat-screen">
      <div
        ref={shellRef}
        className={`sen-chat-shell${showVncPane ? ' has-vnc-pane' : ''}${vncResizing ? ' is-vnc-resizing' : ''}`}
      >
        <ConversationsRail
          open={railOpen}
          loading={isLoadingConversations}
          conversations={conversations}
          activeConvId={activeConvId}
          channelFilter={channelFilter}
          onChangeChannelFilter={setChannelFilter}
          onToggleRail={() => {
            setRailOpen((prev) => {
              const next = !prev;
              if (next && vncPaneOpen) {
                const shellWidth =
                  shellRef.current?.getBoundingClientRect().width ||
                  (typeof window !== 'undefined' && window.innerWidth > 0 ? window.innerWidth : 0);
                if (shellWidth > 0 && shellWidth < 1100) {
                  setVncPaneOpen(false);
                }
              }
              return next;
            });
          }}
          locale={snapshot.locale}
          labels={railLabels}
          onNewChat={handleNewChat}
          onSelectConversation={(id) => {
            void handleSelectConversation(id);
          }}
          onPrefetchConversation={handlePrefetchConversation}
          onRenameConversation={handleRenameConversation}
          onDeleteConversation={handleDeleteConversation}
        />

        <div
          className="sen-chat-main"
          onDragEnter={handleMainDragEnter}
          onDragOver={handleMainDragOver}
          onDragLeave={handleMainDragLeave}
          onDrop={handleMainDrop}
        >
          <ChatDropOverlay state={dragOverlay} locale={snapshot.locale} />
          {/* Top Thread Header */}
          <header className="sen-chat-topbar" data-testid="chat-thread-header">
            <div className="sen-chat-topbar-left">
              {!railOpen ? (
                <button
                  type="button"
                  className="sen-chat-rail-toggle"
                  aria-label={railLabels.expandSidebar}
                  title={railLabels.expandSidebar}
                  data-testid="chat-sidebar-expand"
                  onClick={() => {
                    if (vncPaneOpen) {
                      const shellWidth =
                        shellRef.current?.getBoundingClientRect().width ||
                        (typeof window !== 'undefined' && window.innerWidth > 0
                          ? window.innerWidth
                          : 0);
                      if (shellWidth > 0 && shellWidth < 1100) {
                        setVncPaneOpen(false);
                      }
                    }
                    setRailOpen(true);
                  }}
                >
                  <ChevronRightIcon size={15} />
                </button>
              ) : null}

              {activeConversation?.channel === 'telegram' &&
              (activeConversation.peerDisplayName ||
                activeConversation.peerUsername ||
                activeConversation.peerAvatarDataUrl ||
                activeConversation.botUsername ||
                activeConversation.botAvatarDataUrl) ? (
                <TelegramPeerAvatar
                  name={activeConversation.peerDisplayName ?? activeConversation.title}
                  username={activeConversation.peerUsername ?? activeConversation.botUsername}
                  avatarDataUrl={
                    activeConversation.peerAvatarDataUrl ?? activeConversation.botAvatarDataUrl
                  }
                  botAvatarDataUrl={
                    activeConversation.peerAvatarDataUrl
                      ? activeConversation.botAvatarDataUrl
                      : null
                  }
                  isGroup={activeConversation.peerIsGroup}
                  size={24}
                  showTelegramBadge
                  testId="chat-header-peer-avatar"
                />
              ) : null}

              {editingHeaderTitle &&
              activeConversation &&
              activeConversation.channel !== 'telegram' ? (
                <form
                  className="sen-chat-header-rename-form"
                  onSubmit={(e) => {
                    e.preventDefault();
                    headerRenameCancelledRef.current = true;
                    const clean = headerTitleDraft.trim();
                    setEditingHeaderTitle(false);
                    if (clean && clean !== activeConversation.title) {
                      void handleRenameConversation(activeConversation.id, clean);
                    }
                  }}
                >
                  <input
                    type="text"
                    className="sen-chat-header-rename-input"
                    value={headerTitleDraft}
                    autoFocus
                    onFocus={(e) => {
                      const el = e.currentTarget;
                      el.select();
                      window.requestAnimationFrame(() => {
                        el.scrollLeft = 0;
                      });
                    }}
                    onChange={(e) => {
                      setHeaderTitleDraft(e.target.value);
                    }}
                    onKeyDown={(e) => {
                      if (e.key === 'Escape') {
                        headerRenameCancelledRef.current = true;
                        setEditingHeaderTitle(false);
                      }
                    }}
                    onBlur={() => {
                      const wasCancelled = headerRenameCancelledRef.current;
                      headerRenameCancelledRef.current = false;
                      setEditingHeaderTitle(false);
                      if (!wasCancelled) {
                        const clean = headerTitleDraft.trim();
                        if (clean && clean !== activeConversation.title) {
                          void handleRenameConversation(activeConversation.id, clean);
                        }
                      }
                    }}
                  />
                </form>
              ) : (
                <button
                  type="button"
                  className="sen-chat-topbar-title-btn"
                  disabled={!activeConversation || activeConversation.channel === 'telegram'}
                  onClick={() => {
                    if (!activeConversation || activeConversation.channel === 'telegram') return;
                    headerRenameCancelledRef.current = false;
                    setHeaderTitleDraft(activeConversation.title);
                    setEditingHeaderTitle(true);
                  }}
                >
                  <h2 className="sen-chat-topbar-title">
                    {activeConversation?.title ?? railLabels.newChat}
                  </h2>
                </button>
              )}
              {!editingHeaderTitle && activeConversation?.channel === 'telegram'
                ? (() => {
                    const visiblePeerName = sanitizeVisibleLabel(activeConversation.peerDisplayName);
                    const visiblePeerHandle = sanitizeVisibleLabel(activeConversation.peerUsername);
                    const visibleTitle = sanitizeVisibleLabel(activeConversation.title) ?? '';
                    const headerPeerBadgeText = activeConversation.peerIsGroup
                      ? visiblePeerHandle
                      : visiblePeerName &&
                          visiblePeerName.toLowerCase() !== visibleTitle.toLowerCase()
                        ? [visiblePeerName, visiblePeerHandle].filter(Boolean).join(' · ')
                        : (visiblePeerHandle ?? visiblePeerName);
                    return headerPeerBadgeText ? (
                      <span
                        className="sen-chat-topbar-peer-pill"
                        data-testid="chat-header-peer-badge"
                      >
                        {headerPeerBadgeText}
                      </span>
                    ) : null;
                  })()
                : null}
              {!editingHeaderTitle &&
              activeConversation?.channel === 'telegram' &&
              activeConversation.botUsername ? (
                <span
                  className="sen-chat-topbar-bot-pill"
                  data-testid="chat-header-bot-badge"
                  title={activeConversation.botUsername}
                >
                  {activeConversation.botAvatarDataUrl &&
                  activeConversation.botAvatarDataUrl.startsWith('data:image/') ? (
                    <img
                      src={activeConversation.botAvatarDataUrl}
                      alt=""
                      className="sen-chat-topbar-bot-avatar"
                    />
                  ) : null}
                  <span className="sen-chat-topbar-bot-handle">
                    {activeConversation.botUsername}
                  </span>
                </span>
              ) : null}
            </div>

            {isDesktopAvailable ? (
              <div className="sen-chat-topbar-right">
                <button
                  type="button"
                  className={`sen-chat-vnc-toggle${vncPaneOpen ? ' is-active' : ''}`}
                  data-testid="chat-vnc-toggle-btn"
                  aria-pressed={vncPaneOpen}
                  onClick={handleToggleVncPane}
                >
                  <ComputerVmIcon size={14} />
                  <span
                    className={`sen-chat-vnc-toggle-dot${
                      vncPaneOpen && vncStatus === 'connected' ? ' is-connected' : ''
                    }`}
                    aria-hidden="true"
                  />
                  <span>{isRuLocale ? 'Рабочий стол' : 'Desktop'}</span>
                </button>
              </div>
            ) : null}
          </header>

          {/* Honest Unready Status Card (never fakes replies) */}
          {!isChatReady ? (
            <div className="sen-chat-unready-wrap">
              <div
                className="sen-chat-unready-card"
                role="status"
                data-testid="chat-unready-banner"
              >
                <div className="sen-chat-unready-info">
                  <span className="sen-chat-unready-icon" aria-hidden="true">
                    {!isVmReady ? <ComputerVmIcon size={17} /> : <SparkleCpuIcon size={17} />}
                  </span>
                  <div>
                    <div className="sen-chat-unready-title">
                      {!isVmReady
                        ? formatVmPhaseLabel(snapshot.vm.phase, tr)
                        : tFallback(tr, 'chat.action.configureModel', 'Configure Model')}
                    </div>
                    <div className="sen-chat-unready-desc">
                      {!isVmReady && !isModelConfigured
                        ? `${tFallback(tr, 'chat.startVmToSend', 'Start the Virtual Computer to send messages.')} ${tFallback(tr, 'chat.connectProviderToSend', 'Connect an AI provider to send messages.')}`
                        : !isVmReady
                          ? tFallback(tr, 'chat.startVmToSend', 'Start the Virtual Computer to send messages.')
                          : tFallback(tr, 'chat.connectProviderToSend', 'Connect an AI provider to send messages.')}
                    </div>
                  </div>
                </div>

                <div className="sen-chat-unready-actions">
                  {!isVmReady ? (
                    <Button
                      size="sm"
                      variant="primary"
                      icon={<PlayIcon size={14} />}
                      disabled={isVmBusy}
                      data-testid="chat-unready-start-btn"
                      onClick={handleStartComputer}
                    >
                      {tFallback(tr, 'chat.action.startComputer', 'Start Computer')}
                    </Button>
                  ) : null}
                  {!isModelConfigured ? (
                    <Button
                      size="sm"
                      variant={isVmReady ? 'primary' : 'secondary'}
                      icon={<SparkleCpuIcon size={14} />}
                      data-testid="chat-unready-model-btn"
                      onClick={() => {
                        void runAction((b) => b.navigate('screen-model'));
                      }}
                    >
                      {tFallback(tr, 'chat.action.configureModel', 'Configure Model')}
                    </Button>
                  ) : null}
                </div>
              </div>
            </div>
          ) : null}

          {/* Thread / Empty Workspace */}
          <div className="sen-chat-thread-area">
            <div
              ref={threadRef}
              className="sen-chat-thread"
              onScroll={handleThreadScroll}
              data-testid="chat-thread"
            >
              {showThreadSkeleton ? (
                <ChatThreadSkeleton />
              ) : showEmptyWorkspace ? (
                <div className="sen-chat-empty-state">
                  <div className="sen-chat-empty-orb">
                    <AiParticleOrb mode={orbMode} size={112} />
                  </div>
                  <h3 className="sen-chat-empty-title">
                    {tFallback(tr, 'chat.emptyGreeting', 'What would you like to work on?')}
                  </h3>
                  <p className="sen-chat-empty-subtitle">
                    {tFallback(
                      tr,
                      'chat.emptySubtitle',
                      'Ask anything, dictate with your voice, or run tasks inside your virtual computer.',
                    )}
                  </p>

                  <div className="sen-chat-starters">
                    {starterCards.map((card, idx) => (
                      <button
                        key={card.id}
                        type="button"
                        className="sen-chat-starter-card"
                        data-testid={`chat-starter-${idx}`}
                        onClick={() => {
                          void sendPrompt(card.prompt);
                        }}
                      >
                        <span className="sen-chat-starter-icon" aria-hidden="true">
                          {card.icon}
                        </span>
                        <span className="sen-chat-starter-text">
                          <span className="sen-chat-starter-title">{card.title}</span>
                          <span className="sen-chat-starter-prompt">{card.prompt}</span>
                        </span>
                      </button>
                    ))}
                  </div>
                </div>
              ) : (
                displayedMessages.map((msg, idx) => (
                  <MessageTurn
                    key={msg.id}
                    message={msg}
                    locale={snapshot.locale}
                    isLatestAssistant={idx === latestAssistantIdx}
                    isActivelyStreaming={
                      streamingOverlay !== null &&
                      streamingOverlay.conversationId === activeConvId &&
                      streamingOverlay.messageId === msg.id
                    }
                    conversationPeer={
                      activeConversation
                        ? {
                            isTelegram: activeConversation.channel === 'telegram',
                            isGroup: activeConversation.peerIsGroup,
                            displayName: activeConversation.peerDisplayName,
                            username: activeConversation.peerUsername,
                            avatarDataUrl: activeConversation.peerAvatarDataUrl,
                          }
                        : undefined
                    }
                    copyLabel={copyLabel}
                    copiedLabel={copiedLabel}
                    regenerateLabel={regenerateLabel}
                    retryLabel={retryLabel}
                    stoppedLabel={stoppedLabel}
                    couldNotCompleteLabel={tFallback(tr, 'chat.couldNotComplete', 'Could not complete request')}
                    toolLabels={toolLabels}
                    onOpenUrl={handleOpenUrl}
                    onRegenerate={lastUserPromptForRegenerate ? handleRegenerate : undefined}
                    onStreamAdvance={handleStreamAdvance}
                  />
                ))
              )}
            </div>

            {userScrolledUp && !showEmptyWorkspace ? (
              <button
                type="button"
                className="sen-chat-jump-btn"
                onClick={() => {
                  const el = threadRef.current;
                  if (el) {
                    el.scrollTop = el.scrollHeight;
                    stickToBottomRef.current = true;
                    setUserScrolledUp(false);
                  }
                }}
              >
                ↓
              </button>
            ) : null}
          </div>

          {/* Inline Approval Dock directly above Chat Composer when visible on Chat */}
          {pendingConfirmation && onApproveConfirmation && onDeclineConfirmation ? (
            <div className="sen-chat-inline-approval-wrap">
              <InlineApprovalDock
                key={pendingConfirmation.id}
                confirmation={pendingConfirmation}
                locale={snapshot.locale}
                onApprove={onApproveConfirmation}
                onDecline={onDeclineConfirmation}
              />
            </div>
          ) : null}

          {/* Inline Secret Save Card directly above Chat Composer when assistant requests a secret */}
          {pendingSecretRequest ? (
            <div className="sen-chat-inline-approval-wrap">
              <InlineSecretRequestDock
                key={pendingSecretRequest.id}
                request={pendingSecretRequest}
                locale={snapshot.locale}
                onConfirm={handleConfirmPendingSecret}
                onCancel={handleCancelPendingSecret}
              />
            </div>
          ) : null}

          {/* Sleek Full-Width Bottom Composer Card + Slash Suggestions + Toolbar */}
          <ChatComposer
            draftExternal={externalDraft}
            onConsumeExternalDraft={consumeExternalDraft}
            externalDragging={dragOverlay.active}
            pendingExternalFiles={pendingDroppedFiles}
            onConsumeExternalFiles={consumeExternalFiles}
            pendingExternalAttachments={pendingDroppedAttachments}
            onConsumeExternalAttachments={consumeExternalAttachments}
            isStreaming={isStreaming}
            canSend={isChatReady}
            inputDeviceId={snapshot.dictation.inputDeviceId}
            activeProviderId={effectiveProviderId}
            primaryModelId={effectiveModelId}
            reasoningEffort={snapshot.models.reasoningEffort}
            accounts={snapshot.models.accounts}
            availableModels={snapshot.models.availableModels}
            conversationUsage={activeConversation?.contextUsage ?? null}
            slashCommands={slashCommands}
            tr={tr}
            placeholder={tFallback(tr, 'chat.composerPlaceholder', 'Message Dictator…')}
            sendLabel={tFallback(tr, 'chat.action.send', 'Send')}
            stopLabel={tFallback(tr, 'chat.action.stop', 'Stop')}
            dictateLabel={tFallback(tr, 'chat.action.dictate', 'Dictate')}
            listeningLabel={tFallback(tr, 'dictation.listeningPrompt', 'Listening — say something…')}
            speakingLabel={tFallback(tr, 'dictation.voiceDetected', 'Voice detected')}
            onSelectModel={handleSelectModel}
            onSelectEffort={handleSelectEffort}
            onEnsureModelsLoaded={handleEnsureModelsLoaded}
            sharedFolders={snapshot.vm.sharedFolders ?? []}
            vmReady={snapshot.vm.phase === 'Ready'}
            speechAvailable={speechAvailable}
            activeWorkingDir={activeWorkingDir}
            hasMessages={(activeConversation?.messageCount ?? 0) > 0 || messages.length > 0}
            locale={snapshot.locale}
            onSelectWorkingDir={handleSelectWorkingDir}
            onOpenComputer={() => {
              void runAction((b) => b.navigate('screen-computer'));
            }}
            onSend={(prompt, atts) => {
              void sendPrompt(prompt, atts);
            }}
            onStop={handleStopStreaming}
            queuedMessages={queuedMessages}
            onRemoveQueued={handleRemoveQueuedMessage}
            onClearQueued={handleClearQueuedMessages}
            onDrainQueued={handleDrainQueuedMessages}
          />
        </div>

        {showVncPane ? (
          <>
            <div
              className={`sen-chat-vnc-resizer${vncResizing ? ' is-dragging' : ''}`}
              data-testid="chat-vnc-resizer"
              role="separator"
              aria-orientation="vertical"
              aria-label={
                isRuLocale
                  ? 'Изменить ширину панели рабочего стола'
                  : 'Resize VM desktop pane'
              }
              onPointerDown={handleVncResizerPointerDown}
            />
            <aside
              className="sen-chat-vnc-pane"
              data-testid="chat-vnc-pane"
              style={{ width: vncPaneWidth, flexBasis: vncPaneWidth }}
            >
              <header className="sen-chat-vnc-head">
                <div className="sen-chat-vnc-head-left">
                  <ComputerVmIcon size={15} />
                  <span className="sen-chat-vnc-title">
                    {isRuLocale ? 'Рабочий стол ВМ' : 'VM Desktop'}
                  </span>
                  <span
                    className={`sen-chat-vnc-status ${vncStatusTone}`}
                    data-testid="chat-vnc-status"
                  >
                    <span className="sen-chat-vnc-status-dot" aria-hidden="true" />
                    <span>{vncStatusLabel}</span>
                  </span>
                </div>
                <div className="sen-chat-vnc-actions">
                  <button
                    type="button"
                    className={`sen-chat-vnc-takeover-btn${
                      snapshot.vm.desktopTakeoverActive ? ' is-active' : ''
                    }`}
                    data-testid="chat-vnc-takeover-btn"
                    aria-pressed={snapshot.vm.desktopTakeoverActive}
                    title={
                      snapshot.vm.desktopTakeoverActive
                        ? isRuLocale
                          ? 'Отпустить управление (Ctrl+Alt)'
                          : 'Release control (Ctrl+Alt)'
                        : isRuLocale
                          ? 'Перехватить управление мышью и клавиатурой'
                          : 'Take mouse & keyboard control'
                    }
                    onClick={() => {
                      void runAction((b) =>
                        b.setDesktopTakeover(!snapshot.vm.desktopTakeoverActive),
                      );
                    }}
                  >
                    <KeyboardIcon size={13} />
                    <span>
                      {snapshot.vm.desktopTakeoverActive
                        ? isRuLocale
                          ? 'Отпустить'
                          : 'Release'
                        : isRuLocale
                          ? 'Управление'
                          : 'Control'}
                    </span>
                  </button>
                  <button
                    type="button"
                    className="sen-chat-vnc-icon-btn"
                    data-testid="chat-vnc-detach-btn"
                    aria-label={
                      isRuLocale ? 'Открыть в отдельном окне' : 'Open in detached window'
                    }
                    title={isRuLocale ? 'Открыть в отдельном окне' : 'Open in detached window'}
                    onClick={() => {
                      void runAction((b) => b.openDetachedDesktop());
                    }}
                  >
                    <ExternalLinkIcon size={14} />
                  </button>
                  <button
                    type="button"
                    className="sen-chat-vnc-icon-btn"
                    data-testid="chat-vnc-close-btn"
                    aria-label={isRuLocale ? 'Закрыть панель' : 'Close pane'}
                    title={isRuLocale ? 'Закрыть панель' : 'Close pane'}
                    onClick={() => {
                      setVncPaneOpen(false);
                    }}
                  >
                    <CloseXIcon size={14} />
                  </button>
                </div>
              </header>
              <div
                className={`sen-chat-vnc-stage${
                  snapshot.vm.desktopTakeoverActive ? ' is-takeover' : ''
                }`}
              >
                <VmVncViewport
                  testId="chat-vnc-canvas"
                  wsUrl={snapshot.vm.desktopWsBridgeUrl ?? null}
                  vmPhase={snapshot.vm.phase}
                  takeoverActive={snapshot.vm.desktopTakeoverActive}
                  releaseChord="Ctrl+Alt"
                  onEngageTakeover={() => {
                    void runAction((b) => b.setDesktopTakeover(true));
                  }}
                  onReleaseTakeover={() => {
                    void runAction((b) => b.setDesktopTakeover(false));
                  }}
                  onConnectionChange={setVncStatus}
                />
                {snapshot.vm.desktopTakeoverActive ? (
                  <div className="sen-chat-vnc-hint" data-testid="chat-vnc-release-hint">
                    <kbd>Ctrl+Alt</kbd>
                    <span>
                      {isRuLocale ? 'отпустить управление' : 'release control'}
                    </span>
                  </div>
                ) : null}
              </div>
            </aside>
          </>
        ) : null}
      </div>
    </div>
  );
}
