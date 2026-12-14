import type { SupportedLocale } from '@dictator-liberated/i18n';
import type { RememberedAnswerItem, ScopedAlwaysAllowRule } from '../bridge/types';

export type RememberedAnswerIconKind = 'telegram' | 'terminal' | 'script' | 'shield' | 'history';

export interface FormattedRememberedAnswer {
  readonly title: string;
  readonly badgeLabel: string;
  readonly badgeTone: 'healthy' | 'danger';
  readonly subtitle: string;
  readonly iconKind: RememberedAnswerIconKind;
}

export interface FormattedAlwaysAllowRule {
  readonly title: string;
  readonly subtitle: string;
  readonly iconKind: RememberedAnswerIconKind;
}

export type RememberedAnswerInput = RememberedAnswerItem & {
  readonly targetLabel?: string;
};

export type AlwaysAllowRuleInput = ScopedAlwaysAllowRule & {
  readonly chatId?: string;
};

export interface RememberedAnswerFormatContext {
  readonly locale: SupportedLocale | string;
  readonly alwaysAllowedRules?: readonly AlwaysAllowRuleInput[];
}

interface ActionDescriptor {
  readonly en: string;
  readonly ru: string;
  readonly iconKind: RememberedAnswerIconKind;
  readonly channelEn: string;
  readonly channelRu: string;
}

const TELEGRAM_CHANNEL = { channelEn: 'Telegram', channelRu: 'Telegram' } as const;
const TERMINAL_CHANNEL = { channelEn: 'Terminal', channelRu: 'Терминал' } as const;
const HOST_CHANNEL = { channelEn: 'Host desktop', channelRu: 'Система' } as const;

const KNOWN_ACTIONS: Record<string, ActionDescriptor> = {
  send_personal_message: {
    en: 'Send Telegram message',
    ru: 'Отправка сообщения в Telegram',
    iconKind: 'telegram',
    ...TELEGRAM_CHANNEL,
  },
  send_message: {
    en: 'Send Telegram message',
    ru: 'Отправка сообщения в Telegram',
    iconKind: 'telegram',
    ...TELEGRAM_CHANNEL,
  },
  send_file: {
    en: 'Send Telegram file',
    ru: 'Отправка файла в Telegram',
    iconKind: 'telegram',
    ...TELEGRAM_CHANNEL,
  },
  send_personal_file: {
    en: 'Send Telegram file',
    ru: 'Отправка файла в Telegram',
    iconKind: 'telegram',
    ...TELEGRAM_CHANNEL,
  },
  read_messages: {
    en: 'Read Telegram messages',
    ru: 'Чтение сообщений в Telegram',
    iconKind: 'telegram',
    ...TELEGRAM_CHANNEL,
  },
  read_personal_messages: {
    en: 'Read Telegram messages',
    ru: 'Чтение сообщений в Telegram',
    iconKind: 'telegram',
    ...TELEGRAM_CHANNEL,
  },
  read_search: {
    en: 'Read Telegram messages',
    ru: 'Чтение сообщений в Telegram',
    iconKind: 'telegram',
    ...TELEGRAM_CHANNEL,
  },
  search_messages: {
    en: 'Search Telegram messages',
    ru: 'Поиск сообщений в Telegram',
    iconKind: 'telegram',
    ...TELEGRAM_CHANNEL,
  },
  search_personal_messages: {
    en: 'Search Telegram messages',
    ru: 'Поиск сообщений в Telegram',
    iconKind: 'telegram',
    ...TELEGRAM_CHANNEL,
  },
  list_dialogs: {
    en: 'List Telegram chats',
    ru: 'Список чатов Telegram',
    iconKind: 'telegram',
    ...TELEGRAM_CHANNEL,
  },
  list_chats: {
    en: 'List Telegram chats',
    ru: 'Список чатов Telegram',
    iconKind: 'telegram',
    ...TELEGRAM_CHANNEL,
  },
  terminal: {
    en: 'Run terminal command',
    ru: 'Запуск команды в терминале',
    iconKind: 'terminal',
    ...TERMINAL_CHANNEL,
  },
  shell: {
    en: 'Run terminal command',
    ru: 'Запуск команды в терминале',
    iconKind: 'terminal',
    ...TERMINAL_CHANNEL,
  },
  bash: {
    en: 'Run terminal command',
    ru: 'Запуск команды в терминале',
    iconKind: 'terminal',
    ...TERMINAL_CHANNEL,
  },
  exec: {
    en: 'Run terminal command',
    ru: 'Запуск команды в терминале',
    iconKind: 'terminal',
    ...TERMINAL_CHANNEL,
  },
  show_notification: {
    en: 'Show notification',
    ru: 'Показать уведомление',
    iconKind: 'script',
    ...HOST_CHANNEL,
  },
  set_volume: {
    en: 'Set volume',
    ru: 'Изменить громкость',
    iconKind: 'script',
    ...HOST_CHANNEL,
  },
  create_note: {
    en: 'Create note',
    ru: 'Создать заметку',
    iconKind: 'script',
    ...HOST_CHANNEL,
  },
  todays_events: {
    en: "Today's events",
    ru: 'События на сегодня',
    iconKind: 'script',
    ...HOST_CHANNEL,
  },
  "today's_events_script": {
    en: "Today's events",
    ru: 'События на сегодня',
    iconKind: 'script',
    ...HOST_CHANNEL,
  },
  open_https_link: {
    en: 'Open HTTPS link',
    ru: 'Открыть HTTPS-ссылку',
    iconKind: 'script',
    ...HOST_CHANNEL,
  },
  open_link: {
    en: 'Open HTTPS link',
    ru: 'Открыть HTTPS-ссылку',
    iconKind: 'script',
    ...HOST_CHANNEL,
  },
};

function isRussianLocale(locale: SupportedLocale | string): boolean {
  return String(locale || 'en')
    .trim()
    .toLowerCase()
    .startsWith('ru');
}

function normalizeActionKey(raw: string): string {
  return raw
    .trim()
    .toLowerCase()
    .replace(/[\s-]+/g, '_');
}

function humanizeSlug(raw: string): string {
  const cleaned = raw.trim();
  if (!cleaned) return '';
  if (!/[_-]/.test(cleaned) && /[A-Z]/.test(cleaned)) {
    return cleaned;
  }
  return cleaned
    .split(/[_\-\s]+/)
    .filter(Boolean)
    .map((word) => word.charAt(0).toUpperCase() + word.slice(1).toLowerCase())
    .join(' ');
}

function isHumanTargetLabel(label: string | undefined, rawId?: string): label is string {
  if (!label) return false;
  const trimmed = label.trim();
  if (!trimmed) return false;
  if (rawId) {
    const cleanId = rawId.trim();
    if (trimmed === cleanId || trimmed === `chat:${cleanId}` || trimmed === `conv:${cleanId}`) {
      return false;
    }
  }
  if (/^any chat$/i.test(trimmed)) return false;
  return true;
}

interface ParsedScope {
  readonly rawAction: string;
  readonly targetKind: 'chat' | 'conv' | 'other' | null;
  readonly rawTargetId: string | null;
}

function parseScope(actionTitle: string, scopeLabel: string): ParsedScope {
  const scopeSource = scopeLabel.includes('@')
    ? scopeLabel.trim()
    : actionTitle.includes('@')
      ? actionTitle.trim()
      : '';

  if (scopeSource) {
    const typedMatch = /^([^@\s]+)@(chat|conv):(.+)$/i.exec(scopeSource);
    if (typedMatch && typedMatch[1] && typedMatch[2] && typedMatch[3]) {
      return {
        rawAction: typedMatch[1].trim(),
        targetKind: typedMatch[2].toLowerCase() as 'chat' | 'conv',
        rawTargetId: typedMatch[3].trim(),
      };
    }
    const atIndex = scopeSource.indexOf('@');
    if (atIndex > 0) {
      return {
        rawAction: scopeSource.slice(0, atIndex).trim(),
        targetKind: 'other',
        rawTargetId: scopeSource.slice(atIndex + 1).trim() || null,
      };
    }
  }

  return {
    rawAction: (actionTitle.trim() || scopeLabel.trim()).trim(),
    targetKind: null,
    rawTargetId: null,
  };
}

function resolveAction(
  rawAction: string,
  targetKind: ParsedScope['targetKind'],
  isRu: boolean,
): { readonly label: string; readonly iconKind: RememberedAnswerIconKind; readonly channel: string } {
  const key = normalizeActionKey(rawAction);
  const known = KNOWN_ACTIONS[key];
  if (known) {
    return {
      label: isRu ? known.ru : known.en,
      iconKind: known.iconKind,
      channel: isRu ? known.channelRu : known.channelEn,
    };
  }

  const label = humanizeSlug(rawAction) || (isRu ? 'Действие' : 'Action');
  if (targetKind === 'chat') {
    return {
      label,
      iconKind: 'shield',
      channel: 'Telegram',
    };
  }

  return {
    label,
    iconKind: 'shield',
    channel: isRu ? HOST_CHANNEL.channelRu : HOST_CHANNEL.channelEn,
  };
}

function resolveChatTarget(
  chatId: string,
  explicitTargetLabel: string | undefined,
  normalizedAction: string,
  alwaysAllowedRules: readonly AlwaysAllowRuleInput[] | undefined,
  isRu: boolean,
): string {
  if (isHumanTargetLabel(explicitTargetLabel, chatId)) {
    return explicitTargetLabel.trim();
  }

  if (alwaysAllowedRules && alwaysAllowedRules.length > 0) {
    const byChatId = alwaysAllowedRules.find(
      (rule) =>
        rule.chatId != null &&
        String(rule.chatId).trim() === chatId &&
        isHumanTargetLabel(rule.targetLabel, chatId),
    );
    if (byChatId) {
      return byChatId.targetLabel.trim();
    }

    const byAction = alwaysAllowedRules.find(
      (rule) =>
        rule.chatId == null &&
        normalizeActionKey(rule.action) === normalizedAction &&
        isHumanTargetLabel(rule.targetLabel, chatId),
    );
    if (byAction) {
      return byAction.targetLabel.trim();
    }
  }

  return isRu ? `Чат #${chatId}` : `Chat #${chatId}`;
}

export function formatIsoTimestamp(iso: string | undefined, locale: SupportedLocale | string): string | null {
  if (!iso) return null;
  const trimmed = iso.trim();
  if (!trimmed) return null;

  // Truncate sub-millisecond (microsecond/nanosecond) fractional digits so all JS engines parse reliably.
  const normalized = trimmed.replace(/(\.\d{3})\d+(?=(?:Z|[+-]\d{2}:?\d{2})?$)/, '$1');
  const parsed = new Date(normalized);
  if (Number.isNaN(parsed.getTime())) {
    return null;
  }

  const isRu = isRussianLocale(locale);
  return new Intl.DateTimeFormat(isRu ? 'ru-RU' : 'en-US', {
    dateStyle: 'medium',
    timeStyle: 'short',
  }).format(parsed);
}

export function formatRememberedConfirmation(
  item: RememberedAnswerInput,
  ctx: RememberedAnswerFormatContext,
): FormattedRememberedAnswer {
  const isRu = isRussianLocale(ctx.locale);
  const parsed = parseScope(item.actionTitle, item.scopeLabel);
  const normalizedAction = normalizeActionKey(parsed.rawAction);
  const action = resolveAction(parsed.rawAction, parsed.targetKind, isRu);

  let targetDisplay: string | null = null;
  if (parsed.targetKind === 'chat' && parsed.rawTargetId) {
    targetDisplay = resolveChatTarget(
      parsed.rawTargetId,
      item.targetLabel,
      normalizedAction,
      ctx.alwaysAllowedRules,
      isRu,
    );
  } else if (parsed.targetKind === 'conv') {
    targetDisplay = isHumanTargetLabel(item.targetLabel, parsed.rawTargetId ?? undefined)
      ? item.targetLabel.trim()
      : isRu
        ? 'В диалоге'
        : 'In chat session';
  } else if (parsed.targetKind === 'other' && parsed.rawTargetId) {
    targetDisplay = isHumanTargetLabel(item.targetLabel, parsed.rawTargetId)
      ? item.targetLabel.trim()
      : humanizeSlug(parsed.rawTargetId);
  } else if (isHumanTargetLabel(item.targetLabel)) {
    targetDisplay = item.targetLabel.trim();
  } else {
    const scopeTrimmed = item.scopeLabel.trim();
    if (
      scopeTrimmed &&
      scopeTrimmed !== item.actionTitle.trim() &&
      !scopeTrimmed.includes('@') &&
      normalizeActionKey(scopeTrimmed) !== normalizedAction
    ) {
      targetDisplay = scopeTrimmed;
    }
  }

  const title = targetDisplay ? `${action.label} — ${targetDisplay}` : action.label;
  const isAlwaysAllow = item.decision === 'always-allow';
  const badgeLabel = isAlwaysAllow
    ? isRu
      ? 'Всегда разрешать'
      : 'Always allow'
    : isRu
      ? 'Никогда не разрешать'
      : 'Never allow';
  const badgeTone: 'healthy' | 'danger' = isAlwaysAllow ? 'healthy' : 'danger';

  const formattedDate = formatIsoTimestamp(item.savedIso, ctx.locale);
  const subtitle = formattedDate
    ? isRu
      ? `${action.channel} · Сохранено ${formattedDate}`
      : `${action.channel} · Saved ${formattedDate}`
    : action.channel;

  return {
    title,
    badgeLabel,
    badgeTone,
    subtitle,
    iconKind: action.iconKind,
  };
}

export function formatAlwaysAllowRule(
  rule: AlwaysAllowRuleInput,
  ctx: RememberedAnswerFormatContext,
): FormattedAlwaysAllowRule {
  const isRu = isRussianLocale(ctx.locale);
  const parsed = parseScope(rule.action, rule.action);
  const rawAction = parsed.rawAction || rule.action;
  const resolved = resolveAction(rawAction, parsed.targetKind ?? 'chat', isRu);

  const chatId = rule.chatId?.trim() || (parsed.targetKind === 'chat' ? parsed.rawTargetId : null);
  let targetDisplay: string;
  if (isHumanTargetLabel(rule.targetLabel, chatId ?? undefined)) {
    targetDisplay = rule.targetLabel.trim();
  } else if (chatId) {
    targetDisplay = isRu ? `Чат #${chatId}` : `Chat #${chatId}`;
  } else {
    targetDisplay = isRu ? 'Любой чат' : 'Any chat';
  }

  const title = `${resolved.label} — ${targetDisplay}`;
  const formattedDate = formatIsoTimestamp(rule.grantedIso, ctx.locale);
  const subtitle = formattedDate
    ? isRu
      ? `${resolved.channel} · Сохранено ${formattedDate}`
      : `${resolved.channel} · Saved ${formattedDate}`
    : resolved.channel;

  return {
    title,
    subtitle,
    iconKind: resolved.iconKind,
  };
}
