import { getDirection, normalizeLocale, type SupportedLocale } from '@dictator-liberated/i18n';
import { useBridge } from '../../bridge';
import { MtprotoAuthFlow } from '../../components/mtproto';

const ONBOARDING_MTPROTO_COPY: Record<
  SupportedLocale,
  {
    readonly title: string;
    readonly subtitle: string;
  }
> = {
  en: {
    title: 'Optional: Personal Telegram Account',
    subtitle: 'Connect your Telegram account via QR code or phone number to read personal chats and folders.',
  },
  ru: {
    title: 'Опционально: личный аккаунт Telegram',
    subtitle: 'Подключите аккаунт Telegram по QR-коду или телефону для работы с личными чатами и папками.',
  },
  uk: {
    title: 'Опційно: особистий акаунт Telegram',
    subtitle: 'Підключіть акаунт Telegram за QR-кодом чи телефоном для роботи з особистими чатами й теками.',
  },
  es: {
    title: 'Opcional: Cuenta personal de Telegram',
    subtitle: 'Conecta tu cuenta de Telegram por código QR o teléfono para acceder a chats personales y carpetas.',
  },
  it: {
    title: 'Opzionale: Account Telegram personale',
    subtitle: 'Collega il tuo account Telegram tramite codice QR o telefono per accedere a chat personali e cartelle.',
  },
  fa: {
    title: 'اختیاری: حساب شخصی تلگرام',
    subtitle: 'حساب تلگرام خود را با کد QR یا شماره تلفن متصل کنید تا به گفتگوهای شخصی و پوشه‌ها دسترسی داشته باشید.',
  },
};

export function OnboardingMtprotoStep() {
  const { snapshot } = useBridge();
  const locale = normalizeLocale(snapshot.locale);
  const dir = getDirection(locale);
  const copy = ONBOARDING_MTPROTO_COPY[locale];

  return (
    <div
      dir={dir}
      lang={locale}
      data-layer="OnboardingMtprotoStep"
      data-testid="home-onboarding-mtproto-step"
      style={{
        display: 'flex',
        flexDirection: 'column',
        gap: 10,
        padding: 12,
        borderRadius: 'var(--radius-control, 8px)',
        backgroundColor: 'var(--surface-card, #ffffff)',
        border: '1px solid var(--border-hairline, #e4e4e4)',
      }}
    >
      <div>
        <div style={{ fontSize: 13, fontWeight: 600, color: 'var(--text-primary)' }}>
          {copy.title}
        </div>
        <div style={{ fontSize: 12, color: 'var(--text-secondary)', marginTop: 2 }}>
          {copy.subtitle}
        </div>
      </div>
      <MtprotoAuthFlow compact data-testid="home-mtproto-auth-flow" />
    </div>
  );
}
