import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { createTranslator } from '@dictator-liberated/i18n';
import { isWindowHidden } from '../../utils/windowVisibility';
import {
  SCREEN_STATE_INVENTORY,
  useBridge,
  type AnyScreenStateId,
  type AutoResponderContactRule,
  type AutoResponderPermissions,
  type MessagingStateId,
  type PolicyRuleDecision,
  type ScreenId,
  type TelegramAutoResponderPolicy,
  type TelegramContactItem,
} from '../../bridge';
import {
  Badge,
  Button,
  Card,
  CheckCircleIcon,
  CheckIcon,
  CloseXIcon,
  ConfirmDialog,
  CopyIcon,
  ExternalLinkIcon,
  KeyVaultIcon,
  LinkIcon,
  LogOutIcon,
  PlusIcon,
  RefreshIcon,
  SectionHeader,
  SegmentedControl,
  SecretInput,
  SettingRow,
  ShieldCheckIcon,
  ShieldAlertIcon,
  Stepper,
  Switch,
  Tabs,
  TelegramPaperPlaneIcon,
  TerminalIcon,
  TextInput,
  TrashIcon,
  UpdatesDownloadIcon,
  WarningTriangleIcon,
} from '../../components/ui';
import { useMotion } from '../../theme';
import { formatAlwaysAllowRule } from '../../utils/rememberedAnswerFormat';
import { MtprotoAccountPanel } from './MtprotoAccountPanel';
import '../s09_s15_styles.css';

export interface MessagingPermissionsScreenProps {
  readonly stateOverride?: MessagingStateId;
  readonly highlightedSetting?: string;
  readonly onNavigateScreen?: (screen: ScreenId, state?: AnyScreenStateId) => void;
}

const MESSAGING_STATES = SCREEN_STATE_INVENTORY['screen-messaging'];

type BotBusyAction = 'saving' | 'removing' | 'toggling' | 'pairing' | 'cancelling' | 'unpairing' | null;

const STATE_LABELS: Record<MessagingStateId, string> = {
  'policy-matrix': 'Permissions',
  'full-access': 'Full Access',
  'tamper-seal': 'Tamper Seal',
  'bot-disabled-token': 'Bot Token',
  'bot-unpaired': 'Unpaired',
  'bot-pairing': 'Account & Bot',
  'activity-log': 'Activity Log',
};

export function MessagingPermissionsScreen({
  stateOverride,
  highlightedSetting,
}: MessagingPermissionsScreenProps) {
  const { bridge, snapshot, runAction, pushToast } = useBridge();
  const { reducedMotion } = useMotion();
  const tr = useMemo(() => createTranslator(snapshot.locale), [snapshot.locale]);

  const activeState: MessagingStateId = stateOverride ?? snapshot.activeStates['screen-messaging'];
  const policy = snapshot.telegramPolicy;
  const bot = snapshot.botFather as typeof snapshot.botFather & {
    readonly botAvatarDataUrl?: string | null;
  };

  const isDebugStateBarVisible =
    import.meta.env.DEV &&
    typeof window !== 'undefined' &&
    new URLSearchParams(window.location.search).get('debug') === '1';

  const [tokenInput, setTokenInput] = useState('');
  const [botBusyAction, setBotBusyAction] = useState<BotBusyAction>(null);
  const botBusyRef = useRef<BotBusyAction>(null);
  const [blockChatInput, setBlockChatInput] = useState('');
  const [showAllActivity, setShowAllActivity] = useState(false);
  const [fullAccessConfirmOpen, setFullAccessConfirmOpen] = useState(false);

  const [contactPickerOpen, setContactPickerOpen] = useState(false);
  const [contactSearch, setContactSearch] = useState('');
  const [availableContacts, setAvailableContacts] = useState<readonly TelegramContactItem[]>([]);
  const [contactsLoading, setContactsLoading] = useState(false);
  const [contactsError, setContactsError] = useState<string | null>(null);
  const [customDrafts, setCustomDrafts] = useState<Record<number, string>>({});
  const [optimisticPerms, setOptimisticPerms] = useState<Record<string, boolean>>({});
  const hydratedAvatarIdsRef = useRef<Set<number>>(new Set());

  const isRu = snapshot.locale === 'ru';
  const autoResponder: TelegramAutoResponderPolicy = policy.autoResponder ?? {
    enabled: false,
    contacts: [],
  };
  const mtprotoConnected = snapshot.mtproto.authStep === 'connected';

  const safeRunAction = useCallback(
    (fn: Parameters<typeof runAction>[0]) => {
      return runAction(fn).catch((err: unknown) => {
        pushToast({
          id: `tg-err-${Date.now()}`,
          text: err instanceof Error ? err.message : String(err),
          tone: 'error',
        });
        return null;
      });
    },
    [pushToast, runAction],
  );

  const runBotAction = useCallback(
    async (
      kind: Exclude<BotBusyAction, null>,
      fn: Parameters<typeof runAction>[0],
    ) => {
      if (botBusyRef.current !== null) return null;
      botBusyRef.current = kind;
      setBotBusyAction(kind);
      try {
        return await safeRunAction(fn);
      } finally {
        botBusyRef.current = null;
        setBotBusyAction(null);
      }
    },
    [safeRunAction],
  );

  const activeTab: 'bot-pairing' | 'activity-log' =
    activeState === 'activity-log' ? 'activity-log' : 'bot-pairing';

  const switchState = (next: MessagingStateId) => {
    void safeRunAction((b) => b.setScreenState('screen-messaging', next));
  };

  const ruleOptions: readonly { value: PolicyRuleDecision; label: string }[] = useMemo(
    () => [
      { value: 'allow', label: tr.t('common.allow') },
      { value: 'confirm', label: tr.t('common.confirmRule') },
      { value: 'deny', label: tr.t('common.deny') },
    ],
    [tr],
  );

  const visibleActivity = useMemo(
    () => (showAllActivity ? snapshot.telegramActivity : snapshot.telegramActivity.slice(0, 60)),
    [showAllActivity, snapshot.telegramActivity],
  );

  const groupedActivity = useMemo(() => {
    const groups = new Map<string, typeof visibleActivity>();
    for (const entry of visibleActivity) {
      const list = groups.get(entry.calendarDay) ?? [];
      groups.set(entry.calendarDay, [...list, entry]);
    }
    return Array.from(groups.entries());
  }, [visibleActivity]);

  const tamperDiff = policy.tamperDiff;

  const notifyTelegramUpdated = useCallback(() => {
    pushToast({
      id: `tg-upd-${Date.now()}`,
      text: tr.t('toast.telegramUpdated'),
      tone: 'success',
    });
  }, [pushToast, tr]);

  const commitAutoResponder = useCallback(
    (next: TelegramAutoResponderPolicy) => {
      void safeRunAction((b) => b.updateTelegramPermissions({ autoResponder: next })).then(
        (res) => {
          if (res) {
            notifyTelegramUpdated();
          }
        },
      );
    },
    [notifyTelegramUpdated, safeRunAction],
  );

  const loadContactsForPicker = useCallback(
    (forceRefresh = false) => {
      if (typeof bridge.listMtprotoContacts !== 'function') {
        setAvailableContacts([]);
        return;
      }
      if (forceRefresh) {
        hydratedAvatarIdsRef.current.clear();
      }
      setContactsLoading(true);
      setContactsError(null);
      void bridge
        .listMtprotoContacts(forceRefresh)
        .then((list) => {
          setAvailableContacts(list);
        })
        .catch((err: unknown) => {
          setContactsError(err instanceof Error ? err.message : String(err));
        })
        .finally(() => {
          setContactsLoading(false);
        });
    },
    [bridge],
  );

  const handleToggleContactPicker = () => {
    const nextOpen = !contactPickerOpen;
    setContactPickerOpen(nextOpen);
    if (nextOpen && availableContacts.length === 0 && !contactsLoading) {
      loadContactsForPicker(false);
    }
  };

  const handleAddAutoResponderContact = (contact: TelegramContactItem) => {
    if (autoResponder.contacts.some((c) => c.userId === contact.userId)) {
      return;
    }
    const newRule: AutoResponderContactRule = {
      userId: contact.userId,
      displayName: contact.displayName,
      ...(contact.username ? { username: contact.username } : {}),
      ...(contact.avatarDataUrl ? { avatarDataUrl: contact.avatarDataUrl } : {}),
      enabled: true,
      permissions: {
        allowReply: true,
        allowSendFiles: false,
        allowCreateNotes: true,
        allowReadThisChat: false,
        allowWebSearch: false,
        allowCodeExecution: false,
        allowBrowser: false,
        allowMediaTools: false,
        allowHostNotifications: false,
        allowReadCalendar: false,
        allowMemoryRead: false,
      },
    };
    commitAutoResponder({
      ...autoResponder,
      contacts: [...autoResponder.contacts, newRule],
    });
    setContactPickerOpen(false);
    setContactSearch('');
  };

  const handleRemoveAutoResponderContact = (userId: number) => {
    commitAutoResponder({
      ...autoResponder,
      contacts: autoResponder.contacts.filter((c) => c.userId !== userId),
    });
  };

  const handleToggleContactEnabled = (userId: number, enabled: boolean) => {
    commitAutoResponder({
      ...autoResponder,
      contacts: autoResponder.contacts.map((c) =>
        c.userId === userId ? { ...c, enabled } : c,
      ),
    });
  };

  const handleToggleContactPerm = (
    userId: number,
    key: keyof AutoResponderPermissions,
  ) => {
    const optKey = `${userId}:${key}`;
    const existingRule = autoResponder.contacts.find((c) => c.userId === userId);
    const currentVal =
      optimisticPerms[optKey] !== undefined
        ? optimisticPerms[optKey]
        : Boolean(existingRule?.permissions[key]);
    const nextVal = !currentVal;
    setOptimisticPerms((prev) => ({ ...prev, [optKey]: nextVal }));
    const nextPolicy: TelegramAutoResponderPolicy = {
      ...autoResponder,
      contacts: autoResponder.contacts.map((c) =>
        c.userId === userId
          ? {
              ...c,
              permissions: {
                ...c.permissions,
                [key]: nextVal,
              },
            }
          : c,
      ),
    };
    void safeRunAction((b) => b.updateTelegramPermissions({ autoResponder: nextPolicy }))
      .then((res) => {
        if (res) {
          notifyTelegramUpdated();
        }
      })
      .finally(() => {
        setOptimisticPerms((prev) => {
          if (!(optKey in prev)) return prev;
          const next = { ...prev };
          delete next[optKey];
          return next;
        });
      });
  };

  const handleCommitCustomInstruction = (userId: number, rawValue: string) => {
    const clean = rawValue.trim();
    commitAutoResponder({
      ...autoResponder,
      contacts: autoResponder.contacts.map((c) =>
        c.userId === userId
          ? {
              ...c,
              customInstructions: clean.length > 0 ? clean : null,
            }
          : c,
      ),
    });
  };

  const filteredPickerContacts = useMemo(() => {
    const addedIds = new Set(autoResponder.contacts.map((c) => c.userId));
    const q = contactSearch.trim().toLowerCase();
    return availableContacts.filter((c) => {
      if (addedIds.has(c.userId)) return false;
      if (!q) return true;
      return (
        c.displayName.toLowerCase().includes(q) ||
        (c.username?.toLowerCase().includes(q) ?? false) ||
        String(c.userId).includes(q)
      );
    });
  }, [availableContacts, autoResponder.contacts, contactSearch]);

  useEffect(() => {
    if (!contactPickerOpen || typeof bridge.hydrateMtprotoContactAvatars !== 'function') {
      return;
    }
    const visibleMissing = filteredPickerContacts
      .slice(0, 40)
      .filter((c) => !c.avatarDataUrl && !hydratedAvatarIdsRef.current.has(c.userId))
      .slice(0, 24)
      .map((c) => c.userId);
    if (visibleMissing.length === 0) {
      return;
    }
    for (const id of visibleMissing) {
      hydratedAvatarIdsRef.current.add(id);
    }
    let cancelled = false;
    void bridge
      .hydrateMtprotoContactAvatars(visibleMissing)
      .then((avatarMap) => {
        if (cancelled) return;
        const keys = Object.keys(avatarMap);
        if (keys.length === 0) return;
        setAvailableContacts((prev) =>
          prev.map((c) => {
            const av = avatarMap[c.userId];
            return av && !c.avatarDataUrl ? { ...c, avatarDataUrl: av } : c;
          }),
        );
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [bridge, contactPickerOpen, filteredPickerContacts]);

  const arPermItems: readonly {
    readonly key: keyof AutoResponderPermissions;
    readonly label: string;
    readonly tooltip: string;
  }[] = useMemo(
    () => [
      {
        key: 'allowReply',
        label: isRu ? 'Ответы' : 'Replies',
        tooltip: isRu
          ? 'Разрешить автоответчику отвечать этому контакту в этом ЛС (включая код в тексте).'
          : 'Allow Auto-Responder to reply to this contact in this DM (including inline code).',
      },
      {
        key: 'allowCodeExecution',
        label: isRu ? 'Код и файлы (VM)' : 'Write & run code (VM)',
        tooltip: isRu
          ? 'Написание, редактирование и запуск кода и терминала в изолированной VM (/tmp/auto-responder, без доступа к общим папкам и секретам).'
          : 'Write, edit, and run code/terminal commands inside the isolated VM (/tmp/auto-responder; host shared folders and secrets stay blocked).',
      },
      {
        key: 'allowWebSearch',
        label: isRu ? 'Поиск в интернете' : 'Web search',
        tooltip: isRu
          ? 'Поиск в интернете и чтение публичных веб-страниц (web_search, web_fetch).'
          : 'Search the public web and fetch web pages (web_search, web_fetch).',
      },
      {
        key: 'allowBrowser',
        label: isRu ? 'Браузер (VM)' : 'VM browser',
        tooltip: isRu
          ? 'Использование изолированного браузера внутри VM для открытия публичных сайтов.'
          : 'Use the isolated VM browser to open public websites.',
      },
      {
        key: 'allowSendFiles',
        label: isRu ? 'Отправка файлов' : 'Send files',
        tooltip: isRu
          ? 'Отправка сгенерированного кода, документов и файлов обратно только этому контакту.'
          : 'Send generated code, documents, or media back to this contact only.',
      },
      {
        key: 'allowCreateNotes',
        label: isRu ? 'Заметки для меня' : 'Leave notes',
        tooltip: isRu
          ? 'Сохранять локальные заметки для владельца на этом ПК (host_create_note).'
          : 'Save local notes for the owner on this PC (host_create_note).',
      },
      {
        key: 'allowReadThisChat',
        label: isRu ? 'История этого чата' : 'Read this chat',
        tooltip: isRu
          ? 'Читать недавнюю историю сообщений только в этом диалоге (другие чаты недоступны).'
          : 'Read recent message history in this chat only (other chats stay blocked).',
      },
      {
        key: 'allowMediaTools',
        label: isRu ? 'Изображения и медиа' : 'Vision & media',
        tooltip: isRu
          ? 'Анализ/генерация изображений и аудиоинструменты внутри VM.'
          : 'Analyze or generate images and use audio tools inside the VM.',
      },
      {
        key: 'allowHostNotifications',
        label: isRu ? 'Уведомления на ПК' : 'Desktop alerts',
        tooltip: isRu
          ? 'Показывать системное уведомление владельцу на этом ПК (host_show_notification).'
          : 'Send a native desktop notification to the owner (host_show_notification).',
      },
      {
        key: 'allowReadCalendar',
        label: isRu ? 'Календарь на сегодня' : "Today's calendar",
        tooltip: isRu
          ? 'Просматривать события владельца в календаре на сегодня (host_todays_events).'
          : "Check the owner's calendar events for today (host_todays_events).",
      },
      {
        key: 'allowMemoryRead',
        label: isRu ? 'Поиск в памяти' : 'Read memory',
        tooltip: isRu
          ? 'Поиск по сохранённой памяти ассистента только на чтение (без записи и без секретов).'
          : 'Search saved assistant memory read-only (no memory writes, no vault secrets).',
      },
    ],
    [isRu],
  );

  const renderContactAvatar = (name: string, avatarDataUrl?: string | null) => {
    if (avatarDataUrl && avatarDataUrl.startsWith('data:image/')) {
      return (
        <span className="sen-ar-avatar">
          <img src={avatarDataUrl} alt={name} className="sen-ar-avatar-img" />
        </span>
      );
    }
    const parts = name.trim().split(/\s+/).filter(Boolean);
    const initials =
      parts.length >= 2 && parts[0] && parts[1]
        ? `${Array.from(parts[0])[0] ?? ''}${Array.from(parts[1])[0] ?? ''}`.toUpperCase()
        : Array.from(name.trim()).slice(0, 2).join('').toUpperCase() || 'TG';
    return <span className="sen-ar-avatar">{initials}</span>;
  };

  const renderAutoResponderCard = () => (
    <Card
      data-layer="TelegramAutoResponderCard"
      data-testid="telegram-auto-responder-card"
    >
      <SectionHeader
        title={isRu ? 'Автоответчик (только контакты)' : 'Auto-Responder (Contacts only)'}
        subtitle={
          isRu
            ? 'Отдельно от прав агента: отвечает на входящие ЛС только выбранным контактам с заданными ниже правами.'
            : 'Separate from Agent permissions: replies to incoming DMs only for chosen Telegram contacts with the permissions below.'
        }
        icon={<TelegramPaperPlaneIcon size={15} />}
        actions={
          <Switch
            label={isRu ? 'Включить автоответчик' : 'Enable Auto-Responder'}
            checked={autoResponder.enabled}
            data-testid="switch-auto-responder-enabled"
            onChange={(checked) => {
              commitAutoResponder({ ...autoResponder, enabled: checked });
            }}
          />
        }
      />

      <div className="sen-ar-toolbar">
        <span className="sen-ar-hint">
          {isRu
            ? 'Обычные разрешения агента («Чтение», «Отправка», «Всегда разрешать») больше не включают автоответы.'
            : 'Agent permissions (Read, Send, Saved approvals, Full Access) never trigger auto-replies.'}
        </span>
        <Button
          size="sm"
          variant="primary"
          icon={<PlusIcon size={14} />}
          data-testid="auto-responder-add-contact-btn"
          onClick={handleToggleContactPicker}
        >
          {isRu ? 'Добавить контакт' : 'Add contact'}
        </Button>
      </div>

      {contactPickerOpen ? (
        <div className="sen-ar-picker" data-testid="auto-responder-contact-picker">
          <div className="sen-ar-picker-head">
            <div style={{ flex: '1 1 200px', minWidth: 0 }}>
              <TextInput
                ariaLabel={isRu ? 'Поиск по контактам Telegram' : 'Search Telegram contacts'}
                placeholder={isRu ? 'Поиск по имени или @username…' : 'Search contact name or @username…'}
                value={contactSearch}
                data-testid="auto-responder-contact-search"
                onChange={setContactSearch}
              />
            </div>
            <Button
              size="sm"
              icon={<RefreshIcon size={13} />}
              disabled={contactsLoading}
              data-testid="auto-responder-refresh-contacts-btn"
              onClick={() => {
                loadContactsForPicker(true);
              }}
            >
              {isRu ? 'Обновить' : 'Refresh'}
            </Button>
          </div>

          {!mtprotoConnected && availableContacts.length === 0 && !contactsLoading ? (
            <div className="sen-empty-well">
              {isRu
                ? 'Подключите личный Telegram выше, чтобы загрузить список контактов.'
                : 'Connect your personal Telegram account above to load your contacts.'}
            </div>
          ) : contactsLoading ? (
            <div className="sen-empty-well">
              {isRu ? 'Загрузка контактов Telegram…' : 'Loading Telegram contacts…'}
            </div>
          ) : contactsError ? (
            <div className="sen-empty-well" style={{ color: 'var(--accent-destructive)' }}>
              {contactsError}
            </div>
          ) : filteredPickerContacts.length === 0 ? (
            <div className="sen-empty-well">
              {isRu ? 'Подходящие контакты не найдены.' : 'No matching contacts found.'}
            </div>
          ) : (
            <div className="sen-ar-picker-list" role="list">
              {filteredPickerContacts.slice(0, 40).map((contact) => (
                <button
                  key={contact.userId}
                  type="button"
                  role="listitem"
                  className="sen-ar-picker-item"
                  data-testid={`ar-pick-contact-${contact.userId}`}
                  onClick={() => {
                    handleAddAutoResponderContact(contact);
                  }}
                >
                  {renderContactAvatar(contact.displayName, contact.avatarDataUrl)}
                  <span className="sen-ar-picker-meta">
                    <span className="sen-ar-contact-name">{contact.displayName}</span>
                    {contact.username ? (
                      <span className="sen-ar-contact-handle">{contact.username}</span>
                    ) : null}
                  </span>
                  <span className="sen-ar-picker-add">
                    <PlusIcon size={13} />
                    <span>{isRu ? 'Выбрать' : 'Add'}</span>
                  </span>
                </button>
              ))}
            </div>
          )}
        </div>
      ) : null}

      {autoResponder.contacts.length === 0 ? (
        <div className="sen-empty-well" data-testid="auto-responder-empty">
          {isRu
            ? 'Контакты для автоответчика не выбраны — нейросеть никому не отвечает автоматически.'
            : 'No contacts added — the AI will not auto-reply to any incoming messages.'}
        </div>
      ) : (
        <div className="sen-ar-contacts-list">
          {autoResponder.contacts.map((rule) => {
            const draftVal =
              customDrafts[rule.userId] !== undefined
                ? customDrafts[rule.userId]
                : (rule.customInstructions ?? '');
            return (
              <div
                key={rule.userId}
                className={['sen-ar-contact-card', !rule.enabled ? 'is-paused' : '']
                  .filter(Boolean)
                  .join(' ')}
                data-testid={`ar-contact-row-${rule.userId}`}
              >
                <div className="sen-ar-contact-head">
                  <div className="sen-ar-contact-identity">
                    {renderContactAvatar(rule.displayName, rule.avatarDataUrl)}
                    <div className="sen-ar-contact-titles">
                      <span className="sen-ar-contact-name">{rule.displayName}</span>
                      <span className="sen-ar-contact-handle">
                        {rule.username ?? `ID ${rule.userId}`}
                      </span>
                    </div>
                  </div>
                  <div className="sen-ar-contact-actions">
                    <Switch
                      label={rule.displayName}
                      checked={rule.enabled}
                      data-testid={`ar-contact-toggle-${rule.userId}`}
                      onChange={(checked) => {
                        handleToggleContactEnabled(rule.userId, checked);
                      }}
                    />
                    <Button
                      size="sm"
                      variant="ghost"
                      icon={<TrashIcon size={14} />}
                      aria-label={isRu ? 'Удалить контакт' : 'Remove contact'}
                      data-testid={`ar-contact-remove-${rule.userId}`}
                      onClick={() => {
                        handleRemoveAutoResponderContact(rule.userId);
                      }}
                    >
                      {isRu ? 'Убрать' : 'Remove'}
                    </Button>
                  </div>
                </div>

                <div className="sen-ar-perm-chips" role="group" aria-label={isRu ? 'Права автоответчика' : 'Auto-Responder permissions'}>
                  {arPermItems.map((item) => {
                    const optKey = `${rule.userId}:${item.key}`;
                    const active =
                      optimisticPerms[optKey] !== undefined
                        ? optimisticPerms[optKey]
                        : Boolean(rule.permissions[item.key]);
                    return (
                      <button
                        key={item.key}
                        type="button"
                        aria-pressed={active}
                        title={item.tooltip}
                        className={['sen-ar-perm-chip', active ? 'is-active' : '']
                          .filter(Boolean)
                          .join(' ')}
                        data-testid={`ar-perm-${rule.userId}-${item.key}`}
                        onClick={() => {
                          handleToggleContactPerm(rule.userId, item.key);
                        }}
                      >
                        <span className="sen-ar-perm-check" aria-hidden="true">
                          <CheckIcon size={11} />
                        </span>
                        <span>{item.label}</span>
                      </button>
                    );
                  })}
                </div>

                <div className="sen-ar-note-row">
                  <TextInput
                    ariaLabel={
                      isRu
                        ? `Инструкция для ${rule.displayName}`
                        : `Custom instructions for ${rule.displayName}`
                    }
                    placeholder={
                      isRu
                        ? 'Инструкция для нейросети (необязательно): например, «скажи, что я сплю и оставь заметку»'
                        : 'Optional instruction for AI (e.g. "tell them I am asleep and leave a note")'
                    }
                    value={draftVal ?? ''}
                    data-testid={`ar-custom-note-${rule.userId}`}
                    onChange={(val) => {
                      setCustomDrafts((prev) => ({ ...prev, [rule.userId]: val }));
                    }}
                    onBlur={() => {
                      if ((draftVal ?? '').trim() !== (rule.customInstructions ?? '').trim()) {
                        handleCommitCustomInstruction(rule.userId, draftVal ?? '');
                      }
                    }}
                  />
                </div>
              </div>
            );
          })}
        </div>
      )}
    </Card>
  );

  const handleExportJsonl = () => {
    void bridge
      .exportTelegramActivityLog()
      .then((jsonl) => {
        const clip =
          typeof navigator !== 'undefined' ? (navigator.clipboard as Clipboard | undefined) : undefined;
        if (clip && jsonl) {
          void clip.writeText(jsonl).catch(() => undefined);
        }
        pushToast({
          id: `tg-export-${Date.now()}`,
          text: `${tr.t('common.copied')}: ${snapshot.telegramActivity.length}`,
          tone: 'success',
        });
      })
      .catch((err: unknown) => {
        pushToast({
          id: `tg-export-err-${Date.now()}`,
          text: err instanceof Error ? err.message : String(err),
          tone: 'warning',
        });
      });
  };

  const cleanBotUsername = bot.botUsername ? bot.botUsername.replace(/^@/, '') : '';
  const pairCommand = bot.pairingCode ? `/pair ${bot.pairingCode}` : '';
  const telegramDeepLink =
    cleanBotUsername && bot.pairingCode
      ? `https://t.me/${cleanBotUsername}?start=${encodeURIComponent(bot.pairingCode)}`
      : null;

  const isAwaitingPairing = Boolean(bot.pairingCode && bot.pairingSeal !== 'Paired');
  useEffect(() => {
    if (!isAwaitingPairing || typeof window === 'undefined') {
      return undefined;
    }
    const timer = window.setInterval(() => {
      if (isWindowHidden()) return;
      void runAction((b) => b.getSnapshot()).catch(() => undefined);
    }, 3000);
    return () => {
      window.clearInterval(timer);
    };
  }, [isAwaitingPairing, runAction]);

  const handleCopyPairingCode = () => {
    if (!pairCommand) return;
    const clip =
      typeof navigator !== 'undefined' ? (navigator.clipboard as Clipboard | undefined) : undefined;
    if (clip) {
      void clip.writeText(pairCommand).catch(() => undefined);
    }
    pushToast({
      id: `copy-pair-${Date.now()}`,
      text: `${tr.t('common.copied')}: ${pairCommand}`,
      tone: 'success',
    });
  };

  const botSkeletonStatusText =
    botBusyAction === 'saving'
      ? isRu
        ? 'Проверяем токен и загружаем профиль бота в Telegram…'
        : 'Verifying token & loading bot profile from Telegram…'
      : botBusyAction === 'pairing'
        ? isRu
          ? 'Генерируем одноразовый код привязки…'
          : 'Generating one-time link code…'
        : botBusyAction === 'removing'
          ? isRu
            ? 'Удаляем токен и сбрасываем сессию бота…'
            : 'Removing token and resetting bot session…'
          : botBusyAction === 'unpairing'
            ? isRu
              ? 'Отвязываем аккаунт от бота…'
              : 'Unlinking account from bot…'
            : null;

  const botIconNode = bot.botAvatarDataUrl ? (
    <img
      src={bot.botAvatarDataUrl}
      alt={bot.botUsername ? `@${bot.botUsername}` : tr.t('messaging.bot.title')}
      style={{
        width: '100%',
        height: '100%',
        borderRadius: '50%',
        objectFit: 'cover',
        display: 'block',
      }}
    />
  ) : (
    <TelegramPaperPlaneIcon size={15} />
  );

  return (
    <div
      className="sen-screen-root motion-panel"
      data-layer="Screen_MessagingPermissions"
      data-screen="screen-messaging"
      data-state={activeState}
      data-reduced-motion={reducedMotion ? 'true' : 'false'}
      dir={tr.direction}
    >
      {isDebugStateBarVisible ? (
        <div className="sen-screen-statebar">
          <span className="sen-screen-statebar-title">
            <TelegramPaperPlaneIcon size={15} />
            <span>{tr.t('nav.screen.messaging')}</span>
          </span>
          <div className="sen-state-pills" role="group" aria-label="Messaging states">
            {MESSAGING_STATES.map((st) => (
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

      {/* Sticky Subtabs: Account & Bot (with Permissions & Auto-Responder) -> Activity Log */}
      <div className="sen-sticky-bar">
        <Tabs
          ariaLabel="Telegram sections"
          value={activeTab}
          onChange={(tab) => {
            switchState(tab);
          }}
          items={[
            { id: 'bot-pairing', label: tr.t('messaging.tabs.accountBot') },
            { id: 'activity-log', label: tr.t('messaging.tabs.activity') },
          ]}
        />
      </div>

      {/* Tab 1: Account & Bot (bot-disabled-token | bot-unpaired | bot-pairing) */}
      {activeTab === 'bot-pairing' ? (
        <div
          className="sen-stack"
          data-state={activeState}
          style={{ gap: 14 }}
        >
          <div
            style={{
              display: 'grid',
              gridTemplateColumns: 'repeat(auto-fit, minmax(320px, 1fr))',
              gap: 14,
              alignItems: 'stretch',
            }}
          >
            {/* Left Equal-Height Card: Telegram Bot */}
            <Card data-layer="RemoteBotTokenCard" className="sen-telegram-equal-card">
              <div
                style={{
                  display: 'flex',
                  flexDirection: 'column',
                  justifyContent: 'space-between',
                  gap: 14,
                  height: '100%',
                }}
              >
                <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
                  <SectionHeader
                    title={tr.t('messaging.bot.title')}
                    subtitle={
                      bot.botUsername
                        ? `@${bot.botUsername.replace(/^@/, '')}`
                        : tr.t('oobe.telegram.botDesc')
                    }
                    icon={botIconNode}
                    actions={
                      <Switch
                        label={tr.t('messaging.bot.enableBot')}
                        checked={bot.enabled}
                        disabled={botBusyAction !== null}
                        data-testid="switch-bot-enabled"
                        onChange={(checked) => {
                          void runBotAction('toggling', (b) => b.setBotEnabled(checked)).then(
                            (snap) => {
                              if (snap) {
                                notifyTelegramUpdated();
                              }
                            },
                          );
                        }}
                      />
                    }
                  />

                  <div className="sen-inline-form" style={{ borderTop: 0, paddingTop: 0 }}>
                    <div style={{ flex: '1 1 200px', minWidth: 0 }}>
                      <SecretInput
                        ariaLabel={tr.t('messaging.bot.title')}
                        placeholder={tr.t('messaging.bot.tokenPlaceholder')}
                        value={tokenInput}
                        disabled={botBusyAction !== null}
                        data-testid="bot-token-input"
                        onChange={setTokenInput}
                      />
                    </div>
                    <Button
                      variant="primary"
                      size="sm"
                      icon={
                        botBusyAction === 'saving' ? (
                          <span className="sen-bot-spinner" aria-hidden="true" />
                        ) : (
                          <CheckIcon size={14} />
                        )
                      }
                      disabled={botBusyAction !== null || !tokenInput.trim()}
                      data-testid="bot-save-token-btn"
                      onClick={() => {
                        if (!tokenInput.trim()) return;
                        void runBotAction('saving', (b) => b.saveBotToken(tokenInput.trim())).then(
                          (snap) => {
                            if (snap && !snap.botFather.lastError) {
                              setTokenInput('');
                              notifyTelegramUpdated();
                            }
                          },
                        );
                      }}
                    >
                      {botBusyAction === 'saving'
                        ? isRu
                          ? 'Подключаем…'
                          : 'Connecting…'
                        : tr.t('messaging.bot.saveToken')}
                    </Button>
                  </div>

                  {bot.lastError ? (
                    <div style={{ fontSize: 12, color: 'var(--accent-destructive)' }} role="alert">
                      {bot.lastError}
                    </div>
                  ) : null}

                  {botSkeletonStatusText ? (
                    <div
                      className="sen-bot-skeleton-card"
                      aria-busy="true"
                      role="status"
                      data-testid="bot-loading-skeleton"
                    >
                      <div className="sen-bot-skel-row">
                        <div className="sen-bot-skel-avatar" aria-hidden="true" />
                        <div className="sen-bot-skel-lines" aria-hidden="true">
                          <div className="sen-bot-skel-line" />
                          <div className="sen-bot-skel-line sen-bot-skel-line--short" />
                        </div>
                      </div>
                      <div className="sen-bot-skel-status">{botSkeletonStatusText}</div>
                      <div className="sen-bot-skel-box" aria-hidden="true" />
                    </div>
                  ) : null}

                  {bot.tokenConfigured && bot.maskedTokenPreview ? (
                    <div className="sen-bot-saved-token-box">
                      <div style={{ minWidth: 0 }}>
                        <div style={{ fontSize: 13, fontWeight: 600 }}>
                          {tr.t('messaging.bot.savedTokenTitle')}
                        </div>
                        <div style={{ fontSize: 12, color: 'var(--text-secondary)', marginTop: 2 }}>
                          {tr.t('messaging.bot.savedTokenDesc')}
                        </div>
                      </div>
                      <div className="sen-bot-saved-token-row">
                        <span
                          className="sen-badge sen-badge--mono sen-bot-saved-token-pill"
                          title={bot.maskedTokenPreview}
                        >
                          <bdi dir="ltr">{bot.maskedTokenPreview}</bdi>
                        </span>
                        <div style={{ flexShrink: 0 }}>
                          <Button
                            size="sm"
                            variant="destructive"
                            icon={
                              botBusyAction === 'removing' ? (
                                <span className="sen-bot-spinner" aria-hidden="true" />
                              ) : (
                                <TrashIcon size={14} />
                              )
                            }
                            disabled={botBusyAction !== null}
                            data-testid="bot-remove-token-btn"
                            onClick={() => {
                              void runBotAction('removing', (b) => b.removeBotToken()).then(
                                (snap) => {
                                  if (snap) {
                                    notifyTelegramUpdated();
                                  }
                                },
                              );
                            }}
                          >
                            {tr.t('messaging.bot.removeToken')}
                          </Button>
                        </div>
                      </div>
                    </div>
                  ) : null}

                  {/* Bot Link / Pairing Status */}
                  {bot.pairingSeal === 'Paired' && activeState !== 'bot-unpaired' ? (
                    <div
                      style={{
                        display: 'flex',
                        flexDirection: 'column',
                        gap: 8,
                        padding: '10px 12px',
                        borderRadius: 'var(--radius-control, 8px)',
                        border: '1px solid var(--border-hairline, #e4e4e4)',
                        backgroundColor: 'var(--surface-well, #ebebeb)',
                      }}
                    >
                      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8, flexWrap: 'wrap' }}>
                        <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6, fontSize: 13, fontWeight: 650 }}>
                          <CheckCircleIcon size={15} />
                          <span>{tr.t('messaging.bot.pairedOwnerTitle')}</span>
                        </div>
                        <Badge tone="healthy" mono>
                          {bot.pairedOwnerHandle ? (
                            <bdi dir="ltr">{bot.pairedOwnerHandle}</bdi>
                          ) : (
                            tr.t('model.statusConnected')
                          )}
                        </Badge>
                      </div>
                      <div style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
                        {tr.t('messaging.bot.pairedOwnerDesc')}
                      </div>
                      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8, flexWrap: 'wrap', minWidth: 0 }}>
                        {bot.pairingFingerprint ? (
                          <span
                            className="sen-badge sen-badge--mono"
                            title={tr.t('messaging.bot.pairingFingerprintTitle')}
                            style={{ maxWidth: '100%', minWidth: 0, overflow: 'hidden' }}
                          >
                            <bdi
                              dir="ltr"
                              style={{
                                display: 'block',
                                minWidth: 0,
                                overflow: 'hidden',
                                textOverflow: 'ellipsis',
                                whiteSpace: 'nowrap',
                              }}
                            >
                              {bot.pairingFingerprint}
                            </bdi>
                          </span>
                        ) : (
                          <span />
                        )}
                        <Button
                          size="sm"
                          icon={
                            botBusyAction === 'unpairing' ? (
                              <span className="sen-bot-spinner" aria-hidden="true" />
                            ) : (
                              <LogOutIcon size={14} />
                            )
                          }
                          disabled={botBusyAction !== null}
                          data-testid="bot-unpair-btn"
                          onClick={() => {
                            void runBotAction('unpairing', (b) => b.disconnectBot()).then(
                              (snap) => {
                                if (snap) {
                                  notifyTelegramUpdated();
                                }
                              },
                            );
                          }}
                        >
                          {tr.t('messaging.bot.unpair')}
                        </Button>
                      </div>
                    </div>
                  ) : activeState === 'bot-unpaired' ||
                    (bot.tokenConfigured && !bot.pairingCode && bot.pairingSeal !== 'Paired') ? (
                    <SettingRow
                      title={tr.t('messaging.bot.unpairedTitle')}
                      description={tr.t('messaging.bot.unpairedDesc')}
                      actions={
                        <Button
                          variant="primary"
                          size="sm"
                          icon={
                            botBusyAction === 'pairing' ? (
                              <span className="sen-bot-spinner" aria-hidden="true" />
                            ) : (
                              <LinkIcon size={14} />
                            )
                          }
                          disabled={botBusyAction !== null}
                          data-testid="bot-generate-code-btn"
                          onClick={() => {
                            void runBotAction('pairing', (b) => b.startBotPairing()).then(
                              (snap) => {
                                if (snap) {
                                  notifyTelegramUpdated();
                                }
                              },
                            );
                          }}
                        >
                          {tr.t('messaging.bot.generateCode')}
                        </Button>
                      }
                    />
                  ) : activeState === 'bot-pairing' || bot.pairingCode ? (
                    <div
                      data-layer="RemoteBotPairingCard"
                      style={{
                        display: 'flex',
                        flexDirection: 'column',
                        gap: 10,
                        padding: '12px',
                        borderRadius: 'var(--radius-control, 8px)',
                        border: '1px solid var(--border-hairline, #e4e4e4)',
                        backgroundColor: 'var(--surface-well, #ebebeb)',
                      }}
                    >
                      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8, flexWrap: 'wrap' }}>
                        <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6, fontSize: 13, fontWeight: 650 }}>
                          <KeyVaultIcon size={14} />
                          <span>{tr.t('messaging.bot.pairingCodeTitle')}</span>
                        </div>
                        <Badge tone={bot.pairingBurned ? 'destructive' : 'primary'} mono>
                          {bot.pairingCodeExpiresInSec !== null
                            ? tr.t('messaging.bot.expiresInMinutes', {
                                minutes: Math.max(1, Math.floor(bot.pairingCodeExpiresInSec / 60)),
                              })
                            : tr.t('messaging.bot.expiresIn10m')}
                        </Badge>
                      </div>
                      <div style={{ fontSize: 12, color: 'var(--text-secondary)', lineHeight: 1.45 }}>
                        {isRu
                          ? 'Отправь эту команду (или просто код) боту в Telegram — аккаунт привяжется автоматически.'
                          : 'Send this command (or just the code) to your bot in Telegram — your account will link automatically.'}
                      </div>
                      <div className="sen-pairing-code-box">
                        <bdi dir="ltr" className="sen-pairing-code-value" data-testid="bot-pairing-code">
                          {pairCommand || '—'}
                        </bdi>
                        <div style={{ display: 'inline-flex', gap: 6, flexWrap: 'wrap' }}>
                          {telegramDeepLink ? (
                            <Button
                              variant="primary"
                              size="sm"
                              icon={<ExternalLinkIcon size={13} />}
                              disabled={botBusyAction !== null}
                              data-testid="bot-open-telegram-link"
                              onClick={() => {
                                void bridge.openExternalUrl(telegramDeepLink).catch(() => undefined);
                              }}
                            >
                              {isRu ? `Открыть @${cleanBotUsername}` : `Open @${cleanBotUsername}`}
                            </Button>
                          ) : null}
                          <Button
                            size="sm"
                            icon={<CopyIcon size={13} />}
                            disabled={!bot.pairingCode || botBusyAction !== null}
                            onClick={handleCopyPairingCode}
                          >
                            {tr.t('common.copy')}
                          </Button>
                          <Button
                            size="sm"
                            icon={
                              botBusyAction === 'cancelling' ? (
                                <span className="sen-bot-spinner" aria-hidden="true" />
                              ) : undefined
                            }
                            disabled={botBusyAction !== null}
                            onClick={() => {
                              void runBotAction('cancelling', (b) => b.cancelBotPairing()).then(
                                (snap) => {
                                  if (snap) {
                                    notifyTelegramUpdated();
                                  }
                                },
                              );
                            }}
                          >
                            {tr.t('common.cancel')}
                          </Button>
                        </div>
                      </div>
                      {bot.pairingFailuresTotal > 0 ? (
                        <div style={{ fontSize: 11.5, color: 'var(--text-secondary)' }}>
                          {tr.t('messaging.bot.failuresCount', { count: bot.pairingFailuresTotal })}
                        </div>
                      ) : null}
                      <div className="sen-bot-pairing-live-status">
                        <span className="sen-bot-live-dot" aria-hidden="true" />
                        <span>
                          {isRu
                            ? 'Ожидаем подтверждение от бота в Telegram…'
                            : 'Waiting for confirmation in Telegram…'}
                        </span>
                      </div>
                    </div>
                  ) : null}

                  {bot.tokenConfigured &&
                  !botSkeletonStatusText &&
                  bot.canReadAllGroupMessages === false ? (
                    <div
                      className="sen-bot-group-hint sen-bot-group-hint--warn"
                      data-testid="bot-group-privacy-hint"
                    >
                      {isRu
                        ? 'Группы: включён Privacy Mode («нет доступа к сообщениям»). Чтобы бот отвечал на @упоминания в группе, сделайте его админом группы или в @BotFather отправьте /setprivacy → Disable (затем передобавьте бота в группу). Команда /ask и ответы реплаем на бота работают сразу.'
                        : 'Groups: Telegram Privacy Mode is ON ("has no access to messages"). To reply to @mentions in groups, make the bot a group admin or disable Group Privacy in @BotFather (/setprivacy → Disable, then re-add the bot to the group). /ask and replies to the bot work immediately.'}
                    </div>
                  ) : bot.tokenConfigured &&
                    !botSkeletonStatusText &&
                    bot.canReadAllGroupMessages === true ? (
                    <div
                      className="sen-bot-group-hint sen-bot-group-hint--ok"
                      data-testid="bot-group-privacy-hint"
                    >
                      {isRu
                        ? 'Группы: доступ к сообщениям включён — бот отвечает на @упоминания, реплаи и /ask.'
                        : 'Groups: message access enabled — bot replies to @mentions, replies, and /ask.'}
                    </div>
                  ) : null}

                  {bot.conflict409Count3h > 0 ? (
                    <Card variant="alert" data-layer="Conflict409Card">
                      <SectionHeader
                        title={tr.t('messaging.bot.conflict409Title')}
                        subtitle={tr.t('messaging.bot.conflict409Desc')}
                        icon={<WarningTriangleIcon size={15} />}
                        actions={
                          <Badge tone="warning" mono>
                            {tr.t('messaging.bot.recentConflicts', { count: bot.conflict409Count3h })}
                          </Badge>
                        }
                      />
                    </Card>
                  ) : null}
                </div>

                {/* Anchored 2-step @BotFather guide */}
                <div
                  style={{
                    marginTop: 'auto',
                    padding: '10px 12px',
                    borderRadius: 'var(--radius-control, 8px)',
                    border: '1px solid var(--border-hairline, #e4e4e4)',
                    backgroundColor: 'var(--surface-well, #ebebeb)',
                    display: 'flex',
                    flexDirection: 'column',
                    gap: 4,
                    fontSize: 12,
                    color: 'var(--text-secondary)',
                    lineHeight: 1.45,
                  }}
                >
                  <div>{tr.t('oobe.telegram.botGuideStep1')}</div>
                  <div>{tr.t('oobe.telegram.botGuideStep2')}</div>
                </div>
              </div>
            </Card>

            {/* Right Equal-Height Card: Personal Telegram Account */}
            <MtprotoAccountPanel
              onOpenPermissions={() => {
                switchState(policy.fullAccessEnabled ? 'full-access' : 'policy-matrix');
                if (typeof document !== 'undefined') {
                  const el = document.getElementById('telegram-permissions-section');
                  if (el && typeof el.scrollIntoView === 'function') {
                    el.scrollIntoView({ behavior: reducedMotion ? 'auto' : 'smooth', block: 'start' });
                  }
                }
              }}
            />
          </div>

          {/* Tamper Seal Recovery (when active) */}
          {activeState === 'tamper-seal' || tamperDiff?.detected ? (
            tamperDiff ? (
              <Card variant="danger" data-layer="TamperSealRecoveryCard">
                <SectionHeader
                  title={tr.t('messaging.tamper.title')}
                  subtitle={`${tamperDiff.timestampIso} · ${tamperDiff.reason}`}
                  icon={<WarningTriangleIcon size={15} />}
                  actions={
                    <Badge tone="destructive" mono>
                      {tr.t('messaging.tamper.badge')}
                    </Badge>
                  }
                />
                <div style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
                  <bdi dir="ltr" className="sen-badge sen-badge--mono">
                    {tamperDiff.quarantinedBackupPath}
                  </bdi>
                </div>
                <pre className="sen-mono-block" data-testid="tamper-diff-box">
                  <bdi dir="ltr">{tamperDiff.diffLines.join('\n')}</bdi>
                </pre>
                <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, flexWrap: 'wrap' }}>
                  <Button
                    size="sm"
                    icon={<CheckIcon size={14} />}
                    data-testid="tamper-keep-reset-btn"
                    onClick={() => {
                      void safeRunAction((b) =>
                        b.restoreTamperedPolicy('keep-reset').then(() =>
                          b.setScreenState('screen-messaging', 'policy-matrix'),
                        ),
                      ).then((res) => {
                        if (res) {
                          notifyTelegramUpdated();
                        }
                      });
                    }}
                  >
                    {tr.t('messaging.tamper.keepReset')}
                  </Button>
                  <Button
                    variant="primary"
                    size="sm"
                    icon={<RefreshIcon size={14} />}
                    data-testid="tamper-restore-baseline-btn"
                    onClick={() => {
                      void safeRunAction((b) =>
                        b.restoreTamperedPolicy('restore-baseline').then(() =>
                          b.setScreenState('screen-messaging', 'policy-matrix'),
                        ),
                      ).then((res) => {
                        if (res) {
                          notifyTelegramUpdated();
                        }
                      });
                    }}
                  >
                    {tr.t('messaging.tamper.restoreBaseline')}
                  </Button>
                </div>
              </Card>
            ) : (
              <Card data-layer="TamperSealRecoveryCard">
                <SectionHeader
                  title={tr.t('messaging.tamper.title')}
                  icon={<ShieldCheckIcon size={15} />}
                />
                <div className="sen-empty-well">{tr.t('messaging.log.empty')}</div>
              </Card>
            )
          ) : null}

          {/* Permissions, Action Policy Matrix & Auto-Responder */}
          <div id="telegram-permissions-section" className="sen-stack" style={{ gap: 14 }}>
            {activeState === 'full-access' || policy.fullAccessEnabled ? (
              <>
                <Card variant="alert">
                  <SectionHeader
                    title={tr.t('messaging.fullAccessOn.title')}
                    subtitle={tr.t('messaging.fullAccessOn.desc')}
                    icon={<ShieldAlertIcon size={15} />}
                    actions={
                      <Switch
                        label={tr.t('messaging.fullAccess')}
                        checked={policy.fullAccessEnabled}
                        data-testid="switch-full-access-state"
                        onChange={(checked) => {
                          if (checked) {
                            setFullAccessConfirmOpen(true);
                          } else {
                            void safeRunAction((b) =>
                              b.updateTelegramPermissions({ fullAccessEnabled: false }).then(() =>
                                b.setScreenState('screen-messaging', 'policy-matrix'),
                              ),
                            ).then((res) => {
                              if (res) {
                                notifyTelegramUpdated();
                              }
                            });
                          }
                        }}
                      />
                    }
                  />
                  <div className="sen-callout-accent" style={{ fontSize: 12.5, lineHeight: 1.5 }}>
                    <strong>{tr.t('messaging.fullAccessOn.alwaysPromptTitle')}:</strong>{' '}
                    {tr.t('messaging.fullAccessOn.alwaysPromptDesc')}
                  </div>
                </Card>

                <Card variant="subtle">
                  <SectionHeader
                    title={tr.t('messaging.immutable.title')}
                    icon={<ShieldCheckIcon size={15} />}
                  />
                  <div style={{ fontSize: 12.5, color: 'var(--text-secondary)' }}>
                    {tr.t('messaging.privacy.protectedNote')}
                  </div>
                </Card>
              </>
            ) : (
              <>
                <Card>
                  <SectionHeader
                    title={tr.t('messaging.tabs.permissions')}
                    icon={<TelegramPaperPlaneIcon size={15} />}
                  />
                  <SettingRow
                    id="agent-in-messaging"
                    highlighted={highlightedSetting === 'agent-messaging'}
                    title={tr.t('messaging.agentEnabled')}
                    description={tr.t('messaging.agentEnabledDesc')}
                    actions={
                      <Switch
                        label={tr.t('messaging.agentEnabled')}
                        checked={policy.agentInMessagingEnabled}
                        data-testid="switch-agent-messaging"
                        onChange={(checked) => {
                          void safeRunAction((b) =>
                            b.updateTelegramPermissions({ agentInMessagingEnabled: checked }),
                          ).then((res) => {
                            if (res) {
                              notifyTelegramUpdated();
                            }
                          });
                        }}
                      />
                    }
                  />
                  <SettingRow
                    id="full-access-toggle"
                    highlighted={highlightedSetting === 'full-access'}
                    title={tr.t('messaging.fullAccess')}
                    description={tr.t('messaging.fullAccessDesc')}
                    actions={
                      <Switch
                        label={tr.t('messaging.fullAccess')}
                        checked={policy.fullAccessEnabled}
                        data-testid="switch-full-access"
                        onChange={(checked) => {
                          if (checked) {
                            setFullAccessConfirmOpen(true);
                          } else {
                            void safeRunAction((b) =>
                              b.updateTelegramPermissions({ fullAccessEnabled: false }),
                            ).then((res) => {
                              if (res) {
                                notifyTelegramUpdated();
                              }
                            });
                          }
                        }}
                      />
                    }
                  />
                </Card>

                <Card data-layer="MessagingActionMatrix">
                  <SectionHeader
                    title={tr.t('messaging.matrix.title')}
                    subtitle={
                      isRu
                        ? 'Права для действий агента по твоим запросам (не включает автоответы на входящие).'
                        : 'Permissions for actions you ask the AI agent to run (does not enable incoming auto-replies).'
                    }
                    icon={<ShieldCheckIcon size={15} />}
                    actions={
                      <div style={{ display: 'inline-flex', alignItems: 'center', gap: 8 }}>
                        <span style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
                          {tr.t('messaging.matrix.maxReadBatch')}
                        </span>
                        <Stepper
                          ariaLabel={tr.t('messaging.matrix.maxReadBatch')}
                          value={policy.maxMessagesPerRead}
                          min={5}
                          max={100}
                          step={5}
                          data-testid="messaging-max-read-stepper"
                          onChange={(nextVal) => {
                            void safeRunAction((b) =>
                              b.updateTelegramPermissions({ maxMessagesPerRead: nextVal }),
                            ).then((res) => {
                              if (res) {
                                notifyTelegramUpdated();
                              }
                            });
                          }}
                        />
                      </div>
                    }
                  />
                  <SettingRow
                    title={tr.t('messaging.matrix.readSearch')}
                    actions={
                      <SegmentedControl
                        ariaLabel={tr.t('messaging.matrix.readSearch')}
                        value={policy.readSearchRule}
                        options={ruleOptions}
                        data-testid="rule-read-search"
                        onChange={(decision) => {
                          void safeRunAction((b) =>
                            b.updateTelegramPermissions({ readSearchRule: decision }),
                          ).then((res) => {
                            if (res) {
                              notifyTelegramUpdated();
                            }
                          });
                        }}
                      />
                    }
                  />
                  <SettingRow
                    title={tr.t('messaging.matrix.sendMessage')}
                    actions={
                      <SegmentedControl
                        ariaLabel={tr.t('messaging.matrix.sendMessage')}
                        value={policy.sendMessageFileRule}
                        options={ruleOptions}
                        data-testid="rule-send-message"
                        onChange={(decision) => {
                          void safeRunAction((b) =>
                            b.updateTelegramPermissions({ sendMessageFileRule: decision }),
                          ).then((res) => {
                            if (res) {
                              notifyTelegramUpdated();
                            }
                          });
                        }}
                      />
                    }
                  />
                  <SettingRow
                    title={tr.t('messaging.matrix.savedMessages')}
                    actions={
                      <SegmentedControl
                        ariaLabel={tr.t('messaging.matrix.savedMessages')}
                        value={policy.savedMessagesRule}
                        options={ruleOptions}
                        data-testid="rule-saved-messages"
                        onChange={(decision) => {
                          void safeRunAction((b) =>
                            b.updateTelegramPermissions({ savedMessagesRule: decision }),
                          ).then((res) => {
                            if (res) {
                              notifyTelegramUpdated();
                            }
                          });
                        }}
                      />
                    }
                  />

                  <SettingRow
                    title={tr.t('messaging.matrix.blockedChats')}
                    description={tr.t('messaging.privacy.protectedNote')}
                    actions={
                      <div style={{ display: 'inline-flex', gap: 6, flexWrap: 'wrap' }}>
                        <TextInput
                          ariaLabel={tr.t('messaging.matrix.blockedChats')}
                          placeholder={
                            isRu ? '@channel или -100… ID группы' : '@channel or -100… group ID'
                          }
                          value={blockChatInput}
                          mono
                          style={{ width: 170 }}
                          data-testid="block-chat-input"
                          onChange={setBlockChatInput}
                        />
                        <Button
                          size="sm"
                          icon={<PlusIcon size={14} />}
                          disabled={!blockChatInput.trim()}
                          data-testid="block-chat-btn"
                          onClick={() => {
                            const val = blockChatInput.trim();
                            if (!val) return;
                            void safeRunAction((b) => b.blockTelegramChat(val)).then((snap) => {
                              if (snap) {
                                setBlockChatInput('');
                                notifyTelegramUpdated();
                              }
                            });
                          }}
                        >
                          {tr.t('messaging.matrix.blockChat')}
                        </Button>
                      </div>
                    }
                  />
                  <div className="sen-chip-list" data-testid="blocked-chats-list">
                    {policy.blockedChatIds.length === 0 ? (
                      <div className="sen-empty-well" style={{ width: '100%' }}>
                        {tr.t('messaging.matrix.noBlockedChats')}
                      </div>
                    ) : (
                      policy.blockedChatIds.map((chatId) => {
                        const isImmutable = chatId.trim() === '777000';
                        return (
                          <span
                            key={chatId}
                            className={`sen-chip${isImmutable ? ' sen-chip--immutable' : ''}`}
                          >
                            <bdi dir="ltr">{chatId}</bdi>
                            {!isImmutable && (
                              <button
                                type="button"
                                className="sen-chip-remove-btn"
                                data-testid={`unblock-chat-btn-${chatId}`}
                                aria-label={isRu ? 'Разблокировать чат' : 'Unblock chat'}
                                title={isRu ? 'Разблокировать' : 'Unblock'}
                                onClick={() => {
                                  void safeRunAction((b) =>
                                    b.unblockTelegramChat
                                      ? b.unblockTelegramChat(chatId)
                                      : b.getSnapshot(),
                                  ).then((res) => {
                                    if (res) {
                                      notifyTelegramUpdated();
                                    }
                                  });
                                }}
                              >
                                <CloseXIcon size={12} />
                              </button>
                            )}
                          </span>
                        );
                      })
                    )}
                  </div>

                  <SectionHeader
                    title={tr.t('messaging.matrix.alwaysAllowed')}
                    icon={<CheckCircleIcon size={15} />}
                    actions={<Badge mono>{policy.alwaysAllowedRules.length}</Badge>}
                  />
                  {policy.alwaysAllowedRules.length === 0 ? (
                    <div className="sen-empty-well">{tr.t('messaging.matrix.noSavedApprovals')}</div>
                  ) : (
                    <div>
                      {policy.alwaysAllowedRules.map((rule) => {
                        const fmt = formatAlwaysAllowRule(rule, {
                          locale: snapshot.locale,
                          alwaysAllowedRules: policy.alwaysAllowedRules,
                        });
                        return (
                          <SettingRow
                            key={rule.id}
                            icon={
                              fmt.iconKind === 'terminal' ? (
                                <TerminalIcon size={15} />
                              ) : fmt.iconKind === 'shield' ? (
                                <ShieldCheckIcon size={15} />
                              ) : (
                                <TelegramPaperPlaneIcon size={15} />
                              )
                            }
                            title={fmt.title}
                            description={fmt.subtitle}
                            actions={
                              <Button
                                size="sm"
                                icon={<TrashIcon size={14} />}
                                data-testid={`forget-aa-${rule.id}`}
                                onClick={() => {
                                  void safeRunAction((b) => b.forgetAlwaysAllowRule(rule.id)).then(
                                    (res) => {
                                      if (res) {
                                        notifyTelegramUpdated();
                                      }
                                    },
                                  );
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
              </>
            )}

            {renderAutoResponderCard()}
          </div>
        </div>
      ) : null}

      {/* Tab 2: Activity Log */}
      {activeState === 'activity-log' ? (
        <div className="sen-stack" data-state="activity-log">
          <Card>
            <SectionHeader
              title={tr.t('messaging.log.title')}
              icon={<TerminalIcon size={15} />}
              actions={
                <div style={{ display: 'inline-flex', gap: 6, flexWrap: 'wrap', alignItems: 'center' }}>
                  <Badge mono>{snapshot.telegramActivity.length}</Badge>
                  <Button
                    size="sm"
                    onClick={() => {
                      setShowAllActivity((prev) => !prev);
                    }}
                  >
                    {tr.t('messaging.log.showAll')}
                  </Button>
                  <Button
                    size="sm"
                    icon={<UpdatesDownloadIcon size={14} />}
                    data-testid="export-jsonl-btn"
                    onClick={handleExportJsonl}
                  >
                    {tr.t('messaging.log.exportJsonl')}
                  </Button>
                  <Button
                    size="sm"
                    variant="destructive"
                    icon={<TrashIcon size={14} />}
                    data-testid="clear-tg-log-btn"
                    onClick={() => {
                      void safeRunAction((b) => b.clearTelegramActivityLog()).then((res) => {
                        if (res) {
                          notifyTelegramUpdated();
                        }
                      });
                    }}
                  >
                    {tr.t('messaging.log.clearLog')}
                  </Button>
                </div>
              }
            />

            {groupedActivity.length === 0 ? (
              <div className="sen-empty-well" data-testid="activity-log-empty">
                {tr.t('messaging.log.empty')}
              </div>
            ) : (
              groupedActivity.map(([day, entries]) => (
                <div key={day} className="sen-stack">
                  <div style={{ fontSize: 11.5, fontWeight: 650, color: 'var(--text-secondary)' }}>
                    <bdi dir="ltr">{day}</bdi>
                  </div>
                  {entries.map((entry) => (
                    <SettingRow
                      key={entry.id}
                      title={`${entry.action} · ${entry.target}`}
                      description={`${entry.timestampIso} · ${entry.origin} · ${entry.detail}`}
                      actions={
                        <Badge
                          tone={
                            entry.outcome === 'blocked'
                              ? 'destructive'
                              : entry.outcome === 'declined'
                                ? 'warning'
                                : 'healthy'
                          }
                        >
                          {entry.outcome.toUpperCase()}
                        </Badge>
                      }
                    />
                  ))}
                </div>
              ))
            )}
          </Card>

          {renderAutoResponderCard()}
        </div>
      ) : null}

      {/* Full Access Confirmation Dialog (Return-Unbound) */}
      <ConfirmDialog
        open={fullAccessConfirmOpen}
        destructive
        allowRemember={false}
        title={tr.t('messaging.fullAccessConfirm.title')}
        toolLabel={tr.t('messaging.fullAccessConfirm.toolLabel')}
        callerOrigin={tr.t('messaging.fullAccessConfirm.callerOrigin')}
        detailBody={tr.t('messaging.fullAccessConfirm.detailBody')}
        approveLabel={tr.t('messaging.fullAccessConfirm.approveLabel')}
        declineLabel={tr.t('common.cancel')}
        data-testid="full-access-confirm-dialog"
        onDecline={() => {
          setFullAccessConfirmOpen(false);
        }}
        onApprove={() => {
          setFullAccessConfirmOpen(false);
          void safeRunAction((b) =>
            b.updateTelegramPermissions({ fullAccessEnabled: true }).then(() =>
              b.setScreenState('screen-messaging', 'full-access'),
            ),
          ).then((res) => {
            if (res) {
              notifyTelegramUpdated();
            }
          });
        }}
      />
    </div>
  );
}
