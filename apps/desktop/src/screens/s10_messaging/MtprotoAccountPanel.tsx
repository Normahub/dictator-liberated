import { createTranslator, getDirection, normalizeLocale, type SupportedLocale } from '@dictator-liberated/i18n';
import { useBridge, type PolicyRuleDecision } from '../../bridge';
import { MtprotoAuthFlow } from '../../components/mtproto';
import {
  Badge,
  Button,
  Card,
  ChevronRightIcon,
  SectionHeader,
  ShieldCheckIcon,
  Switch,
  TelegramPaperPlaneIcon,
  type BadgeTone,
} from '../../components/ui';

export interface MtprotoAccountPanelProps {
  readonly onOpenPermissions?: () => void;
}

const PANEL_COPY: Record<
  SupportedLocale,
  {
    readonly title: string;
    readonly hybridActive: string;
    readonly hybridStandby: string;
    readonly policyNote: string;
    readonly permissionsHeading: string;
    readonly pausedLabel: string;
  }
> = {
  en: {
    title: 'Personal Telegram Account',
    hybridActive: 'Your Telegram bot and personal account are both connected.',
    hybridStandby: 'Connect your personal Telegram account to access your chats, folders, and contacts.',
    policyNote: 'Your Telegram permissions and blocked chats apply automatically.',
    permissionsHeading: 'Active Permissions',
    pausedLabel: 'Paused',
  },
  ru: {
    title: 'Личный аккаунт Telegram',
    hybridActive: 'Подключены и бот, и ваш личный аккаунт Telegram.',
    hybridStandby: 'Подключите личный аккаунт Telegram для доступа к вашим чатам, папкам и контактам.',
    policyNote: 'Ваши правила доступа и список заблокированных чатов применяются автоматически.',
    permissionsHeading: 'Активные права',
    pausedLabel: 'На паузе',
  },
  uk: {
    title: 'Особистий акаунт Telegram',
    hybridActive: 'Підключені й бот, і ваш особистий акаунт Telegram.',
    hybridStandby: 'Підключіть особистий акаунт Telegram для доступу до ваших чатів, тек і контактів.',
    policyNote: 'Ваші правила доступу та список заблокованих чатів застосовуються автоматично.',
    permissionsHeading: 'Активні дозволи',
    pausedLabel: 'На паузі',
  },
  es: {
    title: 'Cuenta personal de Telegram',
    hybridActive: 'Tu bot de Telegram y tu cuenta personal están conectados.',
    hybridStandby: 'Conecta tu cuenta personal de Telegram para acceder a tus chats, carpetas y contactos.',
    policyNote: 'Tus permisos de Telegram y chats bloqueados se aplican automáticamente.',
    permissionsHeading: 'Permisos activos',
    pausedLabel: 'En pausa',
  },
  it: {
    title: 'Account Telegram personale',
    hybridActive: 'Il tuo bot Telegram e il tuo account personale sono entrambi connessi.',
    hybridStandby: 'Collega il tuo account Telegram personale per accedere a chat, cartelle e contatti.',
    policyNote: 'I tuoi permessi Telegram e le chat bloccate si applicano automaticamente.',
    permissionsHeading: 'Permessi attivi',
    pausedLabel: 'In pausa',
  },
  fa: {
    title: 'حساب شخصی تلگرام',
    hybridActive: 'ربات تلگرام و حساب شخصی شما هر دو متصل هستند.',
    hybridStandby: 'حساب شخصی تلگرام خود را برای دسترسی به گفتگوها، پوشه‌ها و مخاطبین متصل کنید.',
    policyNote: 'دسترسی‌های تلگرام و گفتگوهای مسدودشده شما به‌طور خودکار اعمال می‌شوند.',
    permissionsHeading: 'دسترسی‌های فعال',
    pausedLabel: 'متوقف',
  },
};

function ruleBadgeMeta(
  decision: PolicyRuleDecision,
  tr: ReturnType<typeof createTranslator>,
): { readonly label: string; readonly tone: BadgeTone } {
  if (decision === 'allow') {
    return { label: tr.t('common.allow'), tone: 'healthy' };
  }
  if (decision === 'deny') {
    return { label: tr.t('common.deny'), tone: 'destructive' };
  }
  return { label: tr.t('common.confirmRule'), tone: 'neutral' };
}

export function MtprotoAccountPanel({ onOpenPermissions }: MtprotoAccountPanelProps = {}) {
  const { snapshot, runAction, pushToast } = useBridge();
  const locale = normalizeLocale(snapshot.locale);
  const dir = getDirection(locale);
  const copy = PANEL_COPY[locale];
  const tr = createTranslator(locale);
  const isConnected = snapshot.mtproto.authStep === 'connected';
  const aiToolsEnabled = snapshot.mtproto.aiToolsEnabled ?? true;
  const policy = snapshot.telegramPolicy;

  const readMeta = !aiToolsEnabled
    ? { label: copy.pausedLabel, tone: 'warning' as BadgeTone }
    : ruleBadgeMeta(policy.readSearchRule, tr);

  const sendMeta = !aiToolsEnabled
    ? { label: copy.pausedLabel, tone: 'warning' as BadgeTone }
    : policy.fullAccessEnabled
      ? { label: tr.t('messaging.fullAccess'), tone: 'warning' as BadgeTone }
      : ruleBadgeMeta(policy.sendMessageFileRule, tr);

  const userBlockedCount = policy.blockedChatIds.filter((c) => c.trim() !== '777000').length;

  const handleOpenPermissions = () => {
    if (onOpenPermissions) {
      onOpenPermissions();
      return;
    }
    void runAction((b) =>
      b.setScreenState(
        'screen-messaging',
        policy.fullAccessEnabled ? 'full-access' : 'policy-matrix',
      ),
    ).catch((err: unknown) => {
      pushToast({
        id: `mtproto-perms-err-${Date.now()}`,
        text: err instanceof Error ? err.message : String(err),
        tone: 'error',
      });
    });
  };

  return (
    <Card
      data-layer="MtprotoPersonalAccountCard"
      data-testid="messaging-mtproto-panel"
      className="sen-telegram-equal-card"
    >
      <div
        dir={dir}
        lang={locale}
        style={{
          display: 'flex',
          flexDirection: 'column',
          justifyContent: 'space-between',
          gap: 12,
          height: '100%',
        }}
      >
        <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
          <SectionHeader
            icon={<TelegramPaperPlaneIcon size={15} />}
            title={copy.title}
            subtitle={snapshot.mtproto.hybridModeActive ? copy.hybridActive : copy.hybridStandby}
            actions={
              <Switch
                data-testid="mtproto-ai-tools-switch"
                checked={aiToolsEnabled}
                label={tr.t('messaging.mtproto.aiToolsLabel') || 'AI tools for Personal Telegram'}
                onChange={(checked) => {
                  void runAction((b) =>
                    typeof b.setMtprotoAiToolsEnabled === 'function'
                      ? b.setMtprotoAiToolsEnabled(checked)
                      : Promise.resolve(snapshot),
                  ).catch((err: unknown) => {
                    pushToast({
                      id: `mtproto-ai-tools-err-${Date.now()}`,
                      text: err instanceof Error ? err.message : String(err),
                      tone: 'error',
                    });
                  });
                }}
              />
            }
          />
          <MtprotoAuthFlow />
          {isConnected ? (
            <div className="sen-mtproto-perms-summary" data-testid="mtproto-permissions-summary">
              <div className="sen-mtproto-perms-head">
                <div className="sen-mtproto-perms-title">
                  <ShieldCheckIcon size={14} />
                  <span>{copy.permissionsHeading}</span>
                </div>
                <Button
                  size="sm"
                  variant="ghost"
                  data-testid="mtproto-open-permissions-btn"
                  onClick={handleOpenPermissions}
                >
                  <span>{tr.t('messaging.tabs.permissions')}</span>
                  <ChevronRightIcon size={13} />
                </Button>
              </div>
              <div className="sen-mtproto-perms-rows">
                <div className="sen-mtproto-perms-row">
                  <span className="sen-mtproto-perms-label">{tr.t('messaging.matrix.readSearch')}</span>
                  <Badge tone={readMeta.tone} data-testid="mtproto-perm-read-badge">
                    {readMeta.label}
                  </Badge>
                </div>
                <div className="sen-mtproto-perms-row">
                  <span className="sen-mtproto-perms-label">{tr.t('messaging.matrix.sendMessage')}</span>
                  <Badge tone={sendMeta.tone} data-testid="mtproto-perm-send-badge">
                    {sendMeta.label}
                  </Badge>
                </div>
                <div className="sen-mtproto-perms-row">
                  <span className="sen-mtproto-perms-label">{tr.t('messaging.matrix.blockedChats')}</span>
                  <Badge tone="neutral" mono data-testid="mtproto-perm-blocked-badge">
                    <bdi dir="ltr">{userBlockedCount}</bdi>
                  </Badge>
                </div>
              </div>
            </div>
          ) : null}
        </div>
        <div style={{ fontSize: 11.5, color: 'var(--text-secondary)', lineHeight: 1.45, marginTop: 'auto' }}>
          {copy.policyNote}
        </div>
      </div>
    </Card>
  );
}
