import { useCallback, useEffect, useId, useRef, useState } from 'react';
import {
  createTranslator,
  getDirection,
  normalizeLocale,
  type SupportedLocale,
} from '@dictator-liberated/i18n';
import { useBridge, type AppSnapshot } from '../../bridge';
import { isWindowHidden } from '../../utils/windowVisibility';
import {
  Button,
  CheckIcon,
  KeyVaultIcon,
  LinkIcon,
  LogOutIcon,
  RefreshIcon,
  SecretInput,
  SendIcon,
  TextInput,
} from '../ui';
import { useMotion } from '../../theme';
import { QrCodeSvg } from './QrCodeSvg';
import './mtproto.css';

interface MtprotoCopy {
  readonly heading: string;
  readonly subheading: string;
  readonly statusDisconnected: string;
  readonly statusQrReady: string;
  readonly statusQrLoading: string;
  readonly statusPhone: string;
  readonly statusCode: string;
  readonly status2fa: string;
  readonly statusConnected: string;
  readonly statusFloodWait: string;
  readonly statusError: string;
  readonly startQrBtn: string;
  readonly qrTitle: string;
  readonly qrDesc: string;
  readonly qrLoadingText: string;
  readonly qrExpiresIn: string;
  readonly qrRefresh: string;
  readonly qrSimulateScan: string;
  readonly usePhoneInstead: string;
  readonly useQrInstead: string;
  readonly phoneTitle: string;
  readonly phoneDesc: string;
  readonly phonePlaceholder: string;
  readonly sendCodeBtn: string;
  readonly codeTitle: string;
  readonly codeDesc: string;
  readonly codePlaceholder: string;
  readonly verifyCodeBtn: string;
  readonly twoFaTitle: string;
  readonly twoFaDesc: string;
  readonly twoFaPlaceholder: string;
  readonly verify2faBtn: string;
  readonly cancelBtn: string;
  readonly connectedAccount: string;
  readonly privacyNote: string;
  readonly logoutBtn: string;
  readonly floodWaitTitle: string;
  readonly floodWaitDesc: string;
  readonly errorTitle: string;
  readonly connectingText: string;
}

const MTPROTO_COPY: Record<SupportedLocale, MtprotoCopy> = {
  en: {
    heading: 'Personal Telegram Account',
    subheading: 'Sign in with Telegram to read your personal chats, folders, and contacts.',
    statusDisconnected: 'Not connected',
    statusQrReady: 'Waiting for QR scan',
    statusQrLoading: 'Preparing QR code…',
    statusPhone: 'Phone number sign-in',
    statusCode: 'Verification code required',
    status2fa: 'Two-step password required',
    statusConnected: 'Connected',
    statusFloodWait: 'Rate-limited by Telegram',
    statusError: 'Sign-in error',
    startQrBtn: 'Sign in with QR code',
    qrTitle: 'Scan with Telegram',
    qrDesc: 'Settings → Devices → Link Desktop Device',
    qrLoadingText: 'Generating QR code…',
    qrExpiresIn: 'Expires in',
    qrRefresh: 'Refresh QR',
    qrSimulateScan: 'Confirm QR scan',
    usePhoneInstead: 'Use phone number instead',
    useQrInstead: 'Use QR code instead',
    phoneTitle: 'Sign in with phone number',
    phoneDesc: 'Enter your phone number to receive a Telegram login code.',
    phonePlaceholder: '+1 555 010 4821',
    sendCodeBtn: 'Send login code',
    codeTitle: 'Enter login code',
    codeDesc: 'Enter the code sent to your Telegram app for',
    codePlaceholder: '12345',
    verifyCodeBtn: 'Verify code',
    twoFaTitle: 'Two-step verification',
    twoFaDesc: 'Enter your Telegram cloud password to complete sign-in.',
    twoFaPlaceholder: 'Two-step password…',
    verify2faBtn: 'Unlock & connect',
    cancelBtn: 'Cancel',
    connectedAccount: 'Telegram Account',
    privacyNote: 'Your session stays encrypted on this device',
    logoutBtn: 'Log out',
    floodWaitTitle: 'Telegram rate limit (FloodWait)',
    floodWaitDesc: 'Waiting for the cooldown timer to finish before sending another request.',
    errorTitle: 'Could not complete sign-in',
    connectingText: 'Connecting to Telegram…',
  },
  ru: {
    heading: 'Личный аккаунт Telegram',
    subheading: 'Войдите в Telegram, чтобы читать личные чаты, папки и контакты.',
    statusDisconnected: 'Не подключён',
    statusQrReady: 'Ожидание сканирования QR',
    statusQrLoading: 'Создание QR-кода…',
    statusPhone: 'Вход по номеру телефона',
    statusCode: 'Требуется код входа',
    status2fa: 'Требуется пароль 2FA',
    statusConnected: 'Подключён',
    statusFloodWait: 'Ограничение частоты Telegram',
    statusError: 'Ошибка входа',
    startQrBtn: 'Войти по QR-коду',
    qrTitle: 'Отсканируйте в Telegram',
    qrDesc: 'Настройки → Устройства → Подключить устройство',
    qrLoadingText: 'Создание QR-кода…',
    qrExpiresIn: 'Обновление через',
    qrRefresh: 'Обновить QR',
    qrSimulateScan: 'Подтвердить сканирование QR',
    usePhoneInstead: 'Войти по номеру телефона',
    useQrInstead: 'Войти по QR-коду',
    phoneTitle: 'Вход по номеру телефона',
    phoneDesc: 'Введите номер телефона для получения кода входа в Telegram.',
    phonePlaceholder: '+7 999 000 1234',
    sendCodeBtn: 'Отправить код',
    codeTitle: 'Введите код входа',
    codeDesc: 'Введите код из приложения Telegram для номера',
    codePlaceholder: '12345',
    verifyCodeBtn: 'Подтвердить код',
    twoFaTitle: 'Двухфакторная аутентификация',
    twoFaDesc: 'Введите облачный пароль Telegram для завершения входа.',
    twoFaPlaceholder: 'Пароль 2FA…',
    verify2faBtn: 'Подключить',
    cancelBtn: 'Отмена',
    connectedAccount: 'Аккаунт Telegram',
    privacyNote: 'Ваша сессия хранится в зашифрованном виде на этом устройстве',
    logoutBtn: 'Выйти',
    floodWaitTitle: 'Ожидание Telegram (FloodWait)',
    floodWaitDesc: 'Ожидание завершения таймера перед следующей попыткой.',
    errorTitle: 'Не удалось выполнить вход',
    connectingText: 'Подключение к Telegram…',
  },
  uk: {
    heading: 'Особистий акаунт Telegram',
    subheading: 'Увійдіть у Telegram, щоб читати особисті чати, теки та контакти.',
    statusDisconnected: 'Не підключено',
    statusQrReady: 'Очікування сканування QR',
    statusQrLoading: 'Створення QR-коду…',
    statusPhone: 'Вхід за номером телефону',
    statusCode: 'Потрібен код входу',
    status2fa: 'Потрібен пароль 2FA',
    statusConnected: 'Підключено',
    statusFloodWait: 'Обмеження частоти Telegram',
    statusError: 'Помилка входу',
    startQrBtn: 'Увійти за QR-кодом',
    qrTitle: 'Відскануйте у Telegram',
    qrDesc: 'Налаштування → Пристрої → Підключити пристрій',
    qrLoadingText: 'Створення QR-коду…',
    qrExpiresIn: 'Дійсний ще',
    qrRefresh: 'Оновити QR',
    qrSimulateScan: 'Підтвердити сканування QR',
    usePhoneInstead: 'Увійти за номером телефону',
    useQrInstead: 'Увійти за QR-кодом',
    phoneTitle: 'Вхід за номером телефону',
    phoneDesc: 'Введіть номер телефону для отримання коду входу в Telegram.',
    phonePlaceholder: '+380 50 000 1234',
    sendCodeBtn: 'Надіслати код',
    codeTitle: 'Введіть код входу',
    codeDesc: 'Введіть код із Telegram для номера',
    codePlaceholder: '12345',
    verifyCodeBtn: 'Підтвердити код',
    twoFaTitle: 'Двоетапна перевірка',
    twoFaDesc: 'Введіть хмарний пароль Telegram для завершення входу.',
    twoFaPlaceholder: 'Пароль 2FA…',
    verify2faBtn: 'Підключити',
    cancelBtn: 'Скасувати',
    connectedAccount: 'Акаунт Telegram',
    privacyNote: 'Ваша сесія зберігається в зашифрованому вигляді на цьому пристрої',
    logoutBtn: 'Вийти',
    floodWaitTitle: 'Обмеження Telegram (FloodWait)',
    floodWaitDesc: 'Очікування завершення таймера перед наступною спробою.',
    errorTitle: 'Не вдалося виконати вхід',
    connectingText: 'Підключення до Telegram…',
  },
  es: {
    heading: 'Cuenta personal de Telegram',
    subheading: 'Inicia sesión con Telegram para leer tus chats personales, carpetas y contactos.',
    statusDisconnected: 'Desconectada',
    statusQrReady: 'Esperando escaneo QR',
    statusQrLoading: 'Generando código QR…',
    statusPhone: 'Inicio con teléfono',
    statusCode: 'Código requerido',
    status2fa: 'Contraseña 2FA requerida',
    statusConnected: 'Conectada',
    statusFloodWait: 'Límite temporal de Telegram',
    statusError: 'Error de acceso',
    startQrBtn: 'Iniciar sesión con código QR',
    qrTitle: 'Escanea con Telegram',
    qrDesc: 'Ajustes → Dispositivos → Vincular dispositivo',
    qrLoadingText: 'Generando código QR…',
    qrExpiresIn: 'Expira en',
    qrRefresh: 'Actualizar QR',
    qrSimulateScan: 'Confirmar escaneo QR',
    usePhoneInstead: 'Usar número de teléfono',
    useQrInstead: 'Usar código QR',
    phoneTitle: 'Iniciar sesión con teléfono',
    phoneDesc: 'Introduce tu número para recibir un código de Telegram.',
    phonePlaceholder: '+34 600 000 123',
    sendCodeBtn: 'Enviar código',
    codeTitle: 'Introduce el código',
    codeDesc: 'Introduce el código enviado a Telegram para',
    codePlaceholder: '12345',
    verifyCodeBtn: 'Verificar código',
    twoFaTitle: 'Verificación en dos pasos',
    twoFaDesc: 'Introduce tu contraseña en la nube de Telegram.',
    twoFaPlaceholder: 'Contraseña 2FA…',
    verify2faBtn: 'Desbloquear y conectar',
    cancelBtn: 'Cancelar',
    connectedAccount: 'Cuenta de Telegram',
    privacyNote: 'Tu sesión permanece cifrada en este dispositivo',
    logoutBtn: 'Cerrar sesión',
    floodWaitTitle: 'Espera de Telegram (FloodWait)',
    floodWaitDesc: 'Esperando el temporizador antes de enviar otra solicitud.',
    errorTitle: 'No se pudo completar el inicio de sesión',
    connectingText: 'Conectando con Telegram…',
  },
  it: {
    heading: 'Account Telegram personale',
    subheading: 'Accedi con Telegram per leggere le tue chat personali, cartelle e contatti.',
    statusDisconnected: 'Disconnesso',
    statusQrReady: 'In attesa di scansione QR',
    statusQrLoading: 'Generazione codice QR…',
    statusPhone: 'Accesso con telefono',
    statusCode: 'Codice richiesto',
    status2fa: 'Password 2FA richiesta',
    statusConnected: 'Connesso',
    statusFloodWait: 'Limite di frequenza Telegram',
    statusError: 'Errore di accesso',
    startQrBtn: 'Accedi con codice QR',
    qrTitle: 'Scansiona con Telegram',
    qrDesc: 'Impostazioni → Dispositivi → Collega dispositivo',
    qrLoadingText: 'Generazione codice QR…',
    qrExpiresIn: 'Scade tra',
    qrRefresh: 'Aggiorna QR',
    qrSimulateScan: 'Conferma scansione QR',
    usePhoneInstead: 'Usa il numero di telefono',
    useQrInstead: 'Usa il codice QR',
    phoneTitle: 'Accedi con numero di telefono',
    phoneDesc: 'Inserisci il tuo numero per ricevere il codice Telegram.',
    phonePlaceholder: '+39 340 000 1234',
    sendCodeBtn: 'Invia codice',
    codeTitle: 'Inserisci il codice',
    codeDesc: 'Inserisci il codice inviato su Telegram per',
    codePlaceholder: '12345',
    verifyCodeBtn: 'Verifica codice',
    twoFaTitle: 'Verifica in due passaggi',
    twoFaDesc: 'Inserisci la password cloud di Telegram per completare l’accesso.',
    twoFaPlaceholder: 'Password 2FA…',
    verify2faBtn: 'Sblocca e connetti',
    cancelBtn: 'Annulla',
    connectedAccount: 'Account Telegram',
    privacyNote: 'La tua sessione rimane crittografata su questo dispositivo',
    logoutBtn: 'Esci',
    floodWaitTitle: 'Attesa Telegram (FloodWait)',
    floodWaitDesc: 'Attesa del timer di ripristino prima di inviare un’altra richiesta.',
    errorTitle: 'Impossibile completare l’accesso',
    connectingText: 'Connessione a Telegram…',
  },
  fa: {
    heading: 'حساب شخصی تلگرام',
    subheading: 'برای خواندن گفتگوهای شخصی، پوشه‌ها و مخاطبین با تلگرام وارد شوید.',
    statusDisconnected: 'متصل نیست',
    statusQrReady: 'در انتظار اسکن QR',
    statusQrLoading: 'در حال ساخت کد QR…',
    statusPhone: 'ورود با شماره تلفن',
    statusCode: 'کد ورود لازم است',
    status2fa: 'گذرواژه دو مرحله‌ای لازم است',
    statusConnected: 'متصل',
    statusFloodWait: 'محدودیت نرخ تلگرام',
    statusError: 'خطای ورود',
    startQrBtn: 'ورود با کد QR',
    qrTitle: 'با تلگرام اسکن کنید',
    qrDesc: 'تنظیمات ← دستگاه‌ها ← اتصال دستگاه دسکتاپ',
    qrLoadingText: 'در حال ساخت کد QR…',
    qrExpiresIn: 'انقضا تا',
    qrRefresh: 'نوسازی QR',
    qrSimulateScan: 'تأیید اسکن QR',
    usePhoneInstead: 'ورود با شماره تلفن',
    useQrInstead: 'ورود با کد QR',
    phoneTitle: 'ورود با شماره تلفن',
    phoneDesc: 'شماره خود را برای دریافت کد تلگرام وارد کنید.',
    phonePlaceholder: '+98 912 000 1234',
    sendCodeBtn: 'ارسال کد',
    codeTitle: 'کد ورود را وارد کنید',
    codeDesc: 'کد ارسال‌شده در تلگرام برای شماره',
    codePlaceholder: '12345',
    verifyCodeBtn: 'تأیید کد',
    twoFaTitle: 'تأیید دو مرحله‌ای',
    twoFaDesc: 'گذرواژه ابری تلگرام را برای تکمیل ورود وارد کنید.',
    twoFaPlaceholder: 'گذرواژه 2FA…',
    verify2faBtn: 'اتصال و گشایش',
    cancelBtn: 'لغو',
    connectedAccount: 'حساب تلگرام',
    privacyNote: 'نشست شما به‌صورت رمزنگاری‌شده روی این دستگاه نگهداری می‌شود',
    logoutBtn: 'خروج',
    floodWaitTitle: 'محدودیت زمانی تلگرام (FloodWait)',
    floodWaitDesc: 'در حال انتظار تا پایان زمان پیش از ارسال درخواست بعدی.',
    errorTitle: 'ورود تکمیل نشد',
    connectingText: 'در حال اتصال به تلگرام…',
  },
};

type SubmittingAction = 'qr' | 'phone' | 'code' | 'resend' | '2fa' | 'logout' | 'switch' | null;

type ExtendedMtprotoStatus = AppSnapshot['mtproto'] & {
  readonly displayName?: string | null;
  readonly avatarDataUrl?: string | null;
};

function isNetworkOrConnectivityError(message: string | null | undefined): boolean {
  if (!message) return false;
  return /network|connect|timeout|timed out|proxy|vpn|unreachable|refused|econn|dns|tls|ssl|socket|offline|reset|blocked|transport|dc\d/i.test(
    message,
  );
}

function computeInitials(name: string): string {
  const cleaned = name.replace(/^@/, '').trim();
  if (!cleaned) return 'TG';
  const words = cleaned.split(/\s+/).filter(Boolean);
  if (words.length >= 2) {
    return `${words[0]?.[0] ?? ''}${words[1]?.[0] ?? ''}`.toUpperCase();
  }
  const letters = cleaned.replace(/[^a-zA-Z0-9\p{L}]/gu, '');
  return (letters.slice(0, 2) || cleaned.slice(0, 2)).toUpperCase();
}

function BlurredQrShimmerSvg({ size, label }: { readonly size: number; readonly label: string }) {
  const gradId = useId();
  const softId = `${gradId}-soft`;
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 100 100"
      role="img"
      aria-label={label}
      className="sen-qr-shimmer-svg"
      data-testid="mtproto-qr-shimmer"
    >
      <defs>
        <radialGradient id={softId} cx="50%" cy="50%" r="50%">
          <stop offset="0%" stopColor="rgba(20, 20, 20, 0.34)" />
          <stop offset="55%" stopColor="rgba(20, 20, 20, 0.16)" />
          <stop offset="100%" stopColor="rgba(20, 20, 20, 0)" />
        </radialGradient>
      </defs>
      <rect x="0" y="0" width="100" height="100" fill="#ffffff" />
      {/* Soft diffused finder corner silhouettes */}
      <circle cx="20" cy="20" r="18" fill={`url(#${softId})`} />
      <circle cx="80" cy="20" r="18" fill={`url(#${softId})`} />
      <circle cx="20" cy="80" r="18" fill={`url(#${softId})`} />
      {/* Soft diffused data cloud dots */}
      <circle cx="50" cy="22" r="10" fill={`url(#${softId})`} />
      <circle cx="48" cy="48" r="14" fill={`url(#${softId})`} />
      <circle cx="72" cy="52" r="11" fill={`url(#${softId})`} />
      <circle cx="24" cy="50" r="10" fill={`url(#${softId})`} />
      <circle cx="54" cy="76" r="12" fill={`url(#${softId})`} />
      <circle cx="78" cy="78" r="13" fill={`url(#${softId})`} />
    </svg>
  );
}

export interface MtprotoAuthFlowProps {
  readonly compact?: boolean;
  readonly 'data-testid'?: string;
}

export function MtprotoAuthFlow({
  compact = false,
  'data-testid': dataTestId = 'mtproto-auth-flow',
}: MtprotoAuthFlowProps) {
  const { bridge, snapshot, pushToast, runAction } = useBridge();
  const { reducedMotion } = useMotion();
  const locale = normalizeLocale(snapshot.locale);
  const dir = getDirection(locale);
  const copy = MTPROTO_COPY[locale];
  const tr = createTranslator(locale);

  const mtproto = snapshot.mtproto as ExtendedMtprotoStatus;

  const [phoneInput, setPhoneInput] = useState('');
  const [codeInput, setCodeInput] = useState('');
  const [password2faInput, setPassword2faInput] = useState('');
  const [qrCountdown, setQrCountdown] = useState<number>(mtproto.qrExpiresInSec ?? 30);
  const [floodCountdown, setFloodCountdown] = useState<number>(
    mtproto.floodWaitSecondsRemaining ?? 0,
  );
  const [localPhoneStep, setLocalPhoneStep] = useState<boolean>(false);
  const [submittingAction, setSubmittingAction] = useState<SubmittingAction>(null);
  const [localError, setLocalError] = useState<string | null>(null);
  const actionGenerationRef = useRef(0);
  const pollInFlightRef = useRef<boolean>(false);
  const autoQrStartedRef = useRef<boolean>(false);
  const phoneModeRef = useRef<boolean>(false);
  const qrRefreshInFlightRef = useRef<boolean>(false);
  const expiredRetryRef = useRef<boolean>(false);
  const [qrRefreshing, setQrRefreshing] = useState<boolean>(false);
  const isBusy = submittingAction !== null;

  const executeMtprotoAction = useCallback(
    async (
      action: Exclude<SubmittingAction, null>,
      fn: Parameters<typeof runAction>[0],
    ): Promise<AppSnapshot | null> => {
      const generation = ++actionGenerationRef.current;
      setLocalError(null);
      setSubmittingAction(action);
      try {
        return await runAction(async (bridge) => {
          if (action !== 'qr' && action !== 'logout' && action !== 'switch') {
            return fn(bridge);
          }
          let timer: number | undefined;
          try {
            const next = await Promise.race([
              fn(bridge),
              new Promise<never>((_, reject) => {
                timer = window.setTimeout(() => reject(new Error(copy.errorTitle)), 60_000);
              }),
            ]);
            if (generation !== actionGenerationRef.current) {
              throw new Error(copy.errorTitle);
            }
            if (next.mtproto.authStep === 'qr-ready' && !next.mtproto.qrLoginUrl) {
              throw new Error(copy.errorTitle);
            }
            return next;
          } finally {
            window.clearTimeout(timer);
          }
        });
      } catch (err: unknown) {
        if (generation !== actionGenerationRef.current) return null;
        const message =
          err instanceof Error && err.message.trim().length > 0
            ? err.message
            : typeof err === 'string' && err.trim().length > 0
              ? err
              : copy.errorTitle;
        setLocalError(message);
        pushToast({
          id: `mtproto-err-${Date.now()}`,
          tone: 'error',
          text: message,
        });
        return null;
      } finally {
        if (generation === actionGenerationRef.current) setSubmittingAction(null);
      }
    },
    [copy.errorTitle, pushToast, runAction],
  );

  useEffect(() => {
    const nextExpiry = mtproto.qrExpiresInSec ?? 30;
    setQrCountdown(nextExpiry);
    if (nextExpiry > 0 && mtproto.qrLoginUrl) {
      setQrRefreshing(false);
      qrRefreshInFlightRef.current = false;
      expiredRetryRef.current = false;
    }
  }, [mtproto.qrLoginUrl, mtproto.qrExpiresInSec]);

  useEffect(() => {
    setFloodCountdown(mtproto.floodWaitSecondsRemaining ?? 0);
  }, [mtproto.floodWaitSecondsRemaining]);

  useEffect(() => {
    if (
      mtproto.authStep === 'awaiting-code' ||
      mtproto.authStep === 'awaiting-2fa' ||
      mtproto.authStep === 'connected'
    ) {
      phoneModeRef.current = false;
      setLocalPhoneStep(false);
    }
    if (mtproto.authStep === 'connected' || mtproto.authStep === 'qr-ready') {
      setLocalError(null);
    }
    if (mtproto.authStep !== 'disconnected') {
      autoQrStartedRef.current = false;
    }
  }, [mtproto.authStep]);

  const handleResetSession = useCallback(async () => {
    phoneModeRef.current = false;
    autoQrStartedRef.current = true;
    qrRefreshInFlightRef.current = false;
    expiredRetryRef.current = false;
    setQrRefreshing(false);
    setLocalPhoneStep(false);
    setPhoneInput('');
    setCodeInput('');
    setPassword2faInput('');
    setLocalError(null);
    const snap = await executeMtprotoAction('logout', (b) => b.logoutMtproto());
    if (snap) {
      pushToast({
        id: `mtproto-reset-${Date.now()}`,
        tone: 'info',
        text: tr.t('toast.telegramUpdated'),
      });
      // Immediately regenerate a fresh QR code after resetting the session so the
      // UI never gets stuck on "Generating QR code..." in disconnected state.
      if (phoneModeRef.current) return;
      const qrSnap = await executeMtprotoAction('qr', (b) => b.startMtprotoQrLogin());
      if (qrSnap?.mtproto.authStep === 'disconnected') {
        setLocalError(copy.errorTitle);
      }
    }
  }, [copy.errorTitle, executeMtprotoAction, pushToast, tr]);

  const handleSwitchAccount = useCallback(async () => {
    phoneModeRef.current = false;
    autoQrStartedRef.current = true;
    setLocalPhoneStep(false);
    setPhoneInput('');
    setCodeInput('');
    setPassword2faInput('');
    setLocalError(null);
    const loggedOut = await executeMtprotoAction('switch', (b) => b.logoutMtproto());
    if (loggedOut) {
      pushToast({
        id: `mtproto-switch-${Date.now()}`,
        tone: 'info',
        text: tr.t('toast.telegramUpdated'),
      });
      await executeMtprotoAction('qr', (b) => b.startMtprotoQrLogin());
    }
  }, [executeMtprotoAction, pushToast, tr]);

  const effectiveStep =
    localPhoneStep &&
    (mtproto.authStep === 'disconnected' ||
      mtproto.authStep === 'qr-ready' ||
      mtproto.authStep === 'awaiting-code' ||
      mtproto.authStep === 'error')
      ? 'awaiting-phone'
      : mtproto.authStep === 'qr-ready' && !mtproto.qrLoginUrl && !isBusy
        ? 'error'
        : mtproto.authStep;

  const isKnownStep =
    effectiveStep === 'disconnected' ||
    effectiveStep === 'qr-ready' ||
    effectiveStep === 'awaiting-phone' ||
    effectiveStep === 'awaiting-code' ||
    effectiveStep === 'awaiting-2fa' ||
    effectiveStep === 'flood-wait' ||
    effectiveStep === 'error' ||
    effectiveStep === 'connected';

  // Auto-generate QR immediately when disconnected in QR mode (single-flight guarded)
  useEffect(() => {
    if (
      mtproto.authStep === 'disconnected' &&
      !localPhoneStep &&
      !phoneModeRef.current &&
      !localError &&
      !mtproto.lastError &&
      !autoQrStartedRef.current &&
      !isBusy
    ) {
      autoQrStartedRef.current = true;
      void executeMtprotoAction('qr', (b) => b.startMtprotoQrLogin());
    }
  }, [
    mtproto.authStep,
    mtproto.lastError,
    localPhoneStep,
    localError,
    isBusy,
    executeMtprotoAction,
  ]);

  // Auto-regenerate expired QR when countdown hits 0 while QR view is open & visible
  const triggerQrRegenerate = useCallback(() => {
    if (
      qrRefreshInFlightRef.current ||
      phoneModeRef.current ||
      localPhoneStep ||
      isBusy
    ) {
      return;
    }
    if (typeof document !== 'undefined' && document.visibilityState !== 'visible') {
      return;
    }
    qrRefreshInFlightRef.current = true;
    setQrRefreshing(true);
    void executeMtprotoAction('qr', (b) => b.startMtprotoQrLogin()).finally(() => {
      qrRefreshInFlightRef.current = false;
      setQrRefreshing(false);
    });
  }, [executeMtprotoAction, isBusy, localPhoneStep]);

  useEffect(() => {
    if (
      mtproto.authStep !== 'qr-ready' ||
      localPhoneStep ||
      localError ||
      mtproto.lastError
    ) {
      return undefined;
    }
    if (qrCountdown === 0) {
      triggerQrRegenerate();
    }
    const handleVisibility = () => {
      if (document.visibilityState === 'visible' && qrCountdown === 0) {
        triggerQrRegenerate();
      }
    };
    document.addEventListener('visibilitychange', handleVisibility);
    return () => {
      document.removeEventListener('visibilitychange', handleVisibility);
    };
  }, [
    mtproto.authStep,
    mtproto.lastError,
    qrCountdown,
    localPhoneStep,
    localError,
    triggerQrRegenerate,
  ]);

  // If backend poll explicitly reports QR expired (and not a transport error), regenerate once automatically
  useEffect(() => {
    if (
      mtproto.authStep === 'error' &&
      mtproto.lastError &&
      /expired/i.test(mtproto.lastError) &&
      !localPhoneStep &&
      !phoneModeRef.current &&
      !expiredRetryRef.current
    ) {
      expiredRetryRef.current = true;
      triggerQrRegenerate();
    }
  }, [mtproto.authStep, mtproto.lastError, localPhoneStep, triggerQrRegenerate]);

  useEffect(() => {
    if (mtproto.authStep !== 'qr-ready') {
      if (mtproto.authStep !== 'error' || !qrRefreshInFlightRef.current) {
        setQrRefreshing(false);
        qrRefreshInFlightRef.current = false;
      }
      return undefined;
    }
    const timer = window.setInterval(() => {
      if (isWindowHidden()) {
        return;
      }
      setQrCountdown((prev) => (prev > 0 ? prev - 1 : 0));
    }, 1000);
    return () => {
      window.clearInterval(timer);
    };
  }, [mtproto.authStep]);

  useEffect(() => {
    if (mtproto.authStep !== 'qr-ready' || localPhoneStep || isBusy || !mtproto.qrLoginUrl) {
      return undefined;
    }
    const timer = window.setInterval(() => {
      if (isWindowHidden()) {
        return;
      }
      if (pollInFlightRef.current) return;
      pollInFlightRef.current = true;
      const generation = actionGenerationRef.current;
      void runAction(async (b) => {
        const next = await b.pollMtprotoQrLogin(false);
        if (generation !== actionGenerationRef.current) {
          throw new Error('Telegram login action superseded the QR poll');
        }
        return next;
      })
        .catch(() => undefined)
        .finally(() => {
          pollInFlightRef.current = false;
        });
    }, 2500);
    return () => {
      window.clearInterval(timer);
    };
  }, [mtproto.authStep, mtproto.qrLoginUrl, isBusy, localPhoneStep, runAction]);

  useEffect(() => {
    if (mtproto.authStep !== 'flood-wait') {
      return undefined;
    }
    const timer = window.setInterval(() => {
      if (isWindowHidden()) {
        return;
      }
      setFloodCountdown((prev) => (prev > 0 ? prev - 1 : 0));
    }, 1000);
    return () => {
      window.clearInterval(timer);
    };
  }, [mtproto.authStep]);

  const qrIsLoading =
    (effectiveStep === 'disconnected' &&
      !localError &&
      !mtproto.lastError &&
      (submittingAction === 'qr' ||
        submittingAction === 'logout' ||
        submittingAction === 'switch' ||
        !autoQrStartedRef.current)) ||
    ((effectiveStep === 'qr-ready' || effectiveStep === 'error') &&
      (qrRefreshing || (effectiveStep === 'qr-ready' && !mtproto.qrLoginUrl)));

  const displayError = qrRefreshing ? null : (localError ?? mtproto.lastError);

  const rawDisplayName =
    mtproto.displayName?.trim() || mtproto.accountLabel?.trim() || copy.connectedAccount;
  const initials = computeInitials(rawDisplayName);
  const subtitleLine =
    mtproto.accountLabel && mtproto.accountLabel.trim() !== rawDisplayName
      ? mtproto.accountLabel.trim()
      : '';

  const qrSize = compact ? 140 : 164;

  return (
    <div
      className="sen-mtproto-flow"
      dir={dir}
      lang={locale}
      data-testid={dataTestId}
      data-mtproto-step={effectiveStep}
      data-reduced-motion={reducedMotion ? 'true' : 'false'}
    >

      {displayError ? (
        <div className="sen-mtproto-error" role="alert" data-testid="mtproto-error-banner">
          {displayError}
        </div>
      ) : null}

      {/* Disconnected -> Auto-QR loading shimmer (or Retry fallback) */}
      {effectiveStep === 'disconnected' ? (
        qrIsLoading ? (
          <div className="sen-mtproto-stage" data-testid="mtproto-stage-qr-loading">
            <div className="sen-mtproto-qr-layout">
              <div className="sen-qr-frame sen-qr-frame--loading" aria-busy="true">
                <BlurredQrShimmerSvg size={qrSize} label={copy.qrLoadingText} />
                <span className="sen-qr-shimmer-sweep" aria-hidden="true" />
              </div>
              <div className="sen-mtproto-qr-meta">
                <h4 className="sen-mtproto-title">{copy.qrTitle}</h4>
                <p className="sen-mtproto-desc">{copy.qrLoadingText}</p>
                <div className="sen-mtproto-actions">
                  <Button
                    size="sm"
                    variant="ghost"
                    data-testid="mtproto-use-phone-btn"
                    onClick={() => {
                      phoneModeRef.current = true;
                      setLocalError(null);
                      setLocalPhoneStep(true);
                    }}
                  >
                    {copy.usePhoneInstead}
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    disabled={submittingAction === 'logout' || submittingAction === 'switch'}
                    data-testid="mtproto-reset-session-btn"
                    onClick={() => {
                      void handleResetSession();
                    }}
                  >
                    {tr.t('mtproto.resetSession')}
                  </Button>
                </div>
              </div>
            </div>
          </div>
        ) : (
          <div className="sen-mtproto-stage" data-testid="mtproto-stage-disconnected">
            <div>
              <h4 className="sen-mtproto-title">{copy.heading}</h4>
              <p className="sen-mtproto-desc">{copy.subheading}</p>
            </div>
            <div className="sen-mtproto-actions">
              <Button
                variant="primary"
                size={compact ? 'sm' : 'md'}
                icon={<LinkIcon size={14} />}
                disabled={isBusy}
                data-testid="mtproto-start-qr-btn"
                onClick={() => {
                  phoneModeRef.current = false;
                  autoQrStartedRef.current = true;
                  setLocalPhoneStep(false);
                  void executeMtprotoAction('qr', (b) => b.startMtprotoQrLogin());
                }}
              >
                {submittingAction === 'qr' ? copy.connectingText : copy.startQrBtn}
              </Button>
              <Button
                variant="secondary"
                size={compact ? 'sm' : 'md'}
                disabled={isBusy}
                data-testid="mtproto-use-phone-btn"
                onClick={() => {
                  phoneModeRef.current = true;
                  setLocalError(null);
                  setLocalPhoneStep(true);
                }}
              >
                {copy.usePhoneInstead}
              </Button>
              <Button
                variant="ghost"
                size={compact ? 'sm' : 'md'}
                disabled={isBusy}
                data-testid="mtproto-reset-session-btn"
                onClick={() => {
                  void handleResetSession();
                }}
              >
                {tr.t('mtproto.resetSession')}
              </Button>
            </div>
          </div>
        )
      ) : null}

      {/* Primary QR Code Login */}
      {effectiveStep === 'qr-ready' ? (
        <div className="sen-mtproto-stage" data-testid="mtproto-stage-qr-ready">
          <div className="sen-mtproto-qr-layout">
            {mtproto.qrLoginUrl && !qrRefreshing ? (
              <div key={mtproto.qrLoginUrl} className="sen-qr-reveal">
                <QrCodeSvg
                  value={mtproto.qrLoginUrl}
                  size={qrSize}
                  label={copy.qrTitle}
                  data-testid="mtproto-qr-svg"
                />
              </div>
            ) : (
              <div className="sen-qr-frame sen-qr-frame--loading" aria-busy="true">
                <BlurredQrShimmerSvg size={qrSize} label={copy.qrLoadingText} />
                <span className="sen-qr-shimmer-sweep" aria-hidden="true" />
              </div>
            )}
            <div className="sen-mtproto-qr-meta">
              <h4 className="sen-mtproto-title">{copy.qrTitle}</h4>
              <p className="sen-mtproto-desc">
                {qrRefreshing ? copy.qrLoadingText : copy.qrDesc}
              </p>
              <div className="sen-mtproto-qr-countdown" data-testid="mtproto-qr-expiry">
                {qrRefreshing ? (
                  copy.statusQrLoading
                ) : (
                  <bdi dir="ltr">{qrCountdown}s</bdi>
                )}
              </div>
              <div className="sen-mtproto-actions">
                {import.meta.env.MODE === 'test' && bridge.mode === 'browser-preview' ? (
                  <Button
                    size="sm"
                    variant="primary"
                    icon={<CheckIcon size={14} />}
                    disabled={isBusy}
                    data-testid="mtproto-simulate-qr-btn"
                    onClick={() => {
                      void executeMtprotoAction('qr', (b) => b.pollMtprotoQrLogin(true));
                    }}
                  >
                    {copy.qrSimulateScan}
                  </Button>
                ) : null}
                <Button
                  size="sm"
                  variant="secondary"
                  icon={<RefreshIcon size={14} />}
                  disabled={isBusy}
                  data-testid="mtproto-refresh-qr-btn"
                  onClick={() => {
                    phoneModeRef.current = false;
                    setLocalPhoneStep(false);
                    setQrRefreshing(true);
                    void executeMtprotoAction('qr', (b) => b.startMtprotoQrLogin()).finally(() => {
                      setQrRefreshing(false);
                    });
                  }}
                >
                  {tr.t('mtproto.refreshQr')}
                </Button>
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={isBusy}
                  data-testid="mtproto-use-phone-btn"
                  onClick={() => {
                    phoneModeRef.current = true;
                    setLocalError(null);
                    setLocalPhoneStep(true);
                  }}
                >
                  {copy.usePhoneInstead}
                </Button>
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={isBusy}
                  data-testid="mtproto-reset-session-btn"
                  onClick={() => {
                    void handleResetSession();
                  }}
                >
                  {tr.t('mtproto.resetSession')}
                </Button>
              </div>
            </div>
          </div>
        </div>
      ) : null}

      {/* Fallback Step 1: Phone Number */}
      {effectiveStep === 'awaiting-phone' ? (
        <form
          className="sen-mtproto-stage sen-mtproto-form"
          data-testid="mtproto-stage-awaiting-phone"
          onSubmit={(e) => {
            e.preventDefault();
            if (!isBusy && phoneInput.trim()) {
              void executeMtprotoAction('phone', (b) =>
                b.startMtprotoPhoneLogin(phoneInput.trim()),
              ).then((snap) => {
                if (
                  snap &&
                  (snap.mtproto.authStep === 'awaiting-code' ||
                    snap.mtproto.authStep === 'awaiting-2fa' ||
                    snap.mtproto.authStep === 'connected')
                ) {
                  phoneModeRef.current = false;
                  setLocalPhoneStep(false);
                }
              });
            }
          }}
        >
          <div>
            <h4 className="sen-mtproto-title">{copy.phoneTitle}</h4>
            <p className="sen-mtproto-desc">{copy.phoneDesc}</p>
          </div>
          <div className="sen-mtproto-field-row">
            <div className="sen-mtproto-field-grow">
              <TextInput
                dir="ltr"
                type="tel"
                mono
                ariaLabel={copy.phoneTitle}
                placeholder={copy.phonePlaceholder}
                value={phoneInput}
                disabled={isBusy}
                data-testid="mtproto-phone-input"
                onChange={setPhoneInput}
              />
            </div>
            <Button
              type="submit"
              variant="primary"
              size="sm"
              icon={<SendIcon size={14} />}
              disabled={isBusy || !phoneInput.trim()}
              data-testid="mtproto-submit-phone-btn"
            >
              {submittingAction === 'phone' ? copy.connectingText : copy.sendCodeBtn}
            </Button>
          </div>
          <div className="sen-mtproto-actions">
            <Button
              size="sm"
              variant="ghost"
              disabled={isBusy}
              data-testid="mtproto-use-qr-btn"
              onClick={() => {
                phoneModeRef.current = false;
                autoQrStartedRef.current = true;
                setLocalPhoneStep(false);
                void executeMtprotoAction('qr', (b) => b.startMtprotoQrLogin());
              }}
            >
              {submittingAction === 'qr' ? copy.connectingText : copy.useQrInstead}
            </Button>
            <Button
              size="sm"
              variant="ghost"
              disabled={isBusy}
              data-testid="mtproto-reset-session-btn"
              onClick={() => {
                void handleResetSession();
              }}
            >
              {tr.t('mtproto.resetSession')}
            </Button>
          </div>
        </form>
      ) : null}

      {/* Fallback Step 2: Login Code */}
      {effectiveStep === 'awaiting-code' ? (
        <form
          className="sen-mtproto-stage sen-mtproto-form"
          data-testid="mtproto-stage-awaiting-code"
          onSubmit={(e) => {
            e.preventDefault();
            if (!isBusy && codeInput.trim()) {
              void executeMtprotoAction('code', (b) => b.submitMtprotoCode(codeInput)).then(
                (snap) => {
                  if (snap?.mtproto.authStep === 'connected') {
                    setCodeInput('');
                    setPhoneInput('');
                    pushToast({
                      id: `mtproto-connected-${Date.now()}`,
                      tone: 'success',
                      text: tr.t('toast.telegramUpdated'),
                    });
                  }
                },
              );
            }
          }}
        >
          <div>
            <h4 className="sen-mtproto-title">{copy.codeTitle}</h4>
            <p className="sen-mtproto-desc">
              {copy.codeDesc}{' '}
              {mtproto.maskedPhoneHint ? (
                <bdi dir="ltr" data-testid="mtproto-masked-phone">
                  {mtproto.maskedPhoneHint}
                </bdi>
              ) : null}
            </p>
          </div>
          <div className="sen-mtproto-field-row">
            <div className="sen-mtproto-field-grow">
              <TextInput
                dir="ltr"
                inputMode="numeric"
                mono
                ariaLabel={copy.codeTitle}
                placeholder={copy.codePlaceholder}
                value={codeInput}
                disabled={isBusy}
                data-testid="mtproto-code-input"
                onChange={setCodeInput}
              />
            </div>
            <Button
              type="submit"
              variant="primary"
              size="sm"
              icon={<CheckIcon size={14} />}
              disabled={isBusy || !codeInput.trim()}
              data-testid="mtproto-submit-code-btn"
            >
              {submittingAction === 'code' ? copy.connectingText : copy.verifyCodeBtn}
            </Button>
          </div>
          <div className="sen-mtproto-actions">
            <Button
              size="sm"
              variant="secondary"
              icon={<RefreshIcon size={14} />}
              disabled={isBusy}
              data-testid="mtproto-resend-code-btn"
              onClick={() => {
                void executeMtprotoAction('resend', (b) => {
                  const ext = b as typeof b & {
                    mtprotoResendCode?: () => Promise<AppSnapshot>;
                  };
                  if (typeof ext.mtprotoResendCode === 'function') {
                    return ext.mtprotoResendCode();
                  }
                  if (phoneInput.trim()) {
                    return b.startMtprotoPhoneLogin(phoneInput.trim());
                  }
                  return b.startMtprotoQrLogin();
                }).then((snap) => {
                  if (snap) {
                    pushToast({
                      id: `mtproto-resend-${Date.now()}`,
                      tone: 'info',
                      text: tr.t('toast.telegramUpdated'),
                    });
                  }
                });
              }}
            >
              {submittingAction === 'resend' ? copy.connectingText : tr.t('mtproto.resendCode')}
            </Button>
            <Button
              size="sm"
              variant="ghost"
              disabled={isBusy}
              data-testid="mtproto-change-phone-btn"
              onClick={() => {
                setCodeInput('');
                phoneModeRef.current = true;
                setLocalError(null);
                setLocalPhoneStep(true);
              }}
            >
              {tr.t('mtproto.changePhone')}
            </Button>
            <Button
              size="sm"
              variant="ghost"
              disabled={isBusy}
              data-testid="mtproto-reset-session-btn"
              onClick={() => {
                void handleResetSession();
              }}
            >
              {tr.t('mtproto.resetSession')}
            </Button>
          </div>
        </form>
      ) : null}

      {/* Fallback Step 3: 2FA Cloud Password */}
      {effectiveStep === 'awaiting-2fa' ? (
        <form
          className="sen-mtproto-stage sen-mtproto-form"
          data-testid="mtproto-stage-awaiting-2fa"
          onSubmit={(e) => {
            e.preventDefault();
            if (!isBusy && password2faInput.trim()) {
              void executeMtprotoAction('2fa', (b) => b.submitMtproto2fa(password2faInput)).then(
                (snap) => {
                  if (snap?.mtproto.authStep === 'connected') {
                    setPassword2faInput('');
                    setCodeInput('');
                    setPhoneInput('');
                    pushToast({
                      id: `mtproto-2fa-ok-${Date.now()}`,
                      tone: 'success',
                      text: tr.t('toast.telegramUpdated'),
                    });
                  }
                },
              );
            }
          }}
        >
          <div>
            <h4 className="sen-mtproto-title">{copy.twoFaTitle}</h4>
            <p className="sen-mtproto-desc">
              {copy.twoFaDesc}
              {mtproto.twoFactorHint ? ` (${mtproto.twoFactorHint})` : ''}
            </p>
            <p className="sen-mtproto-desc" data-testid="mtproto-2fa-retry-hint">
              {tr.t('mtproto.twoFaRetryHint')}
            </p>
          </div>
          <div className="sen-mtproto-field-row">
            <div className="sen-mtproto-field-grow">
              <SecretInput
                ariaLabel={copy.twoFaTitle}
                placeholder={copy.twoFaPlaceholder}
                value={password2faInput}
                data-testid="mtproto-2fa-input"
                onChange={setPassword2faInput}
              />
            </div>
            <Button
              type="submit"
              variant="primary"
              size="sm"
              icon={<CheckIcon size={14} />}
              disabled={isBusy || !password2faInput.trim()}
              data-testid="mtproto-submit-2fa-btn"
            >
              {submittingAction === '2fa' ? copy.connectingText : copy.verify2faBtn}
            </Button>
          </div>
          <div className="sen-mtproto-actions">
            <Button
              size="sm"
              variant="secondary"
              disabled={isBusy}
              data-testid="mtproto-switch-account-btn"
              onClick={() => {
                void handleSwitchAccount();
              }}
            >
              {tr.t('mtproto.switchAccount')}
            </Button>
            <Button
              size="sm"
              variant="ghost"
              disabled={isBusy}
              data-testid="mtproto-cancel-auth-btn"
              onClick={() => {
                void handleResetSession();
              }}
            >
              {tr.t('mtproto.resetSession')}
            </Button>
          </div>
        </form>
      ) : null}

      {/* FloodWait Backoff State */}
      {effectiveStep === 'flood-wait' ? (
        <div className="sen-mtproto-wait" role="status" data-testid="mtproto-stage-flood-wait">
          <div style={{ fontWeight: 650, marginBottom: 4 }}>
            {copy.floodWaitTitle} · <bdi dir="ltr">{floodCountdown}s</bdi>
          </div>
          <div>{copy.floodWaitDesc}</div>
          <div className="sen-mtproto-actions" style={{ marginTop: 10 }}>
            <Button
              size="sm"
              variant="primary"
              icon={<RefreshIcon size={14} />}
              disabled={isBusy || floodCountdown > 0}
              data-testid="mtproto-flood-retry-btn"
              onClick={() => {
                phoneModeRef.current = false;
                autoQrStartedRef.current = true;
                setLocalPhoneStep(false);
                void executeMtprotoAction('qr', (b) => b.startMtprotoQrLogin());
              }}
            >
              {tr.t('common.tryAgain')}
            </Button>
            <Button
              size="sm"
              variant="ghost"
              disabled={isBusy}
              data-testid="mtproto-reset-session-btn"
              onClick={() => {
                void handleResetSession();
              }}
            >
              {tr.t('mtproto.resetSession')}
            </Button>
          </div>
        </div>
      ) : null}

      {/* Error State (show blurred QR shimmer while auto-regenerating an expired QR) */}
      {effectiveStep === 'error' ? (
        qrRefreshing ? (
          <div className="sen-mtproto-stage" data-testid="mtproto-stage-qr-loading">
            <div className="sen-mtproto-qr-layout">
              <div className="sen-qr-frame sen-qr-frame--loading" aria-busy="true">
                <BlurredQrShimmerSvg size={qrSize} label={copy.qrLoadingText} />
                <span className="sen-qr-shimmer-sweep" aria-hidden="true" />
              </div>
              <div className="sen-mtproto-qr-meta">
                <h4 className="sen-mtproto-title">{copy.qrTitle}</h4>
                <p className="sen-mtproto-desc">{copy.qrLoadingText}</p>
                <div className="sen-mtproto-actions">
                  <Button
                    size="sm"
                    variant="ghost"
                    data-testid="mtproto-use-phone-btn"
                    onClick={() => {
                      phoneModeRef.current = true;
                      setLocalError(null);
                      setLocalPhoneStep(true);
                    }}
                  >
                    {copy.usePhoneInstead}
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    disabled={submittingAction === 'logout' || submittingAction === 'switch'}
                    data-testid="mtproto-reset-session-btn"
                    onClick={() => {
                      void handleResetSession();
                    }}
                  >
                    {tr.t('mtproto.resetSession')}
                  </Button>
                </div>
              </div>
            </div>
          </div>
        ) : (
          <div className="sen-mtproto-stage" data-testid="mtproto-stage-error">
            <h4 className="sen-mtproto-title">{copy.errorTitle}</h4>
            {!displayError || isNetworkOrConnectivityError(displayError) ? (
              <p className="sen-mtproto-desc" data-testid="mtproto-offline-guidance">
                {tr.t('mtproto.offlineGuidance')}
              </p>
            ) : null}
            <div className="sen-mtproto-actions">
              <Button
                size="sm"
                variant="primary"
                icon={<RefreshIcon size={14} />}
                disabled={isBusy}
                data-testid="mtproto-retry-qr-btn"
                onClick={() => {
                  phoneModeRef.current = false;
                  autoQrStartedRef.current = true;
                  setLocalPhoneStep(false);
                  void executeMtprotoAction('qr', (b) => b.startMtprotoQrLogin());
                }}
              >
                {submittingAction === 'qr' ? copy.connectingText : copy.startQrBtn}
              </Button>
              <Button
                size="sm"
                disabled={isBusy}
                data-testid="mtproto-retry-phone-btn"
                onClick={() => {
                  phoneModeRef.current = true;
                  setLocalError(null);
                  setLocalPhoneStep(true);
                }}
              >
                {copy.usePhoneInstead}
              </Button>
              <Button
                size="sm"
                variant="ghost"
                disabled={isBusy}
                data-testid="mtproto-reset-session-btn"
                onClick={() => {
                  void handleResetSession();
                }}
              >
                {tr.t('mtproto.resetSession')}
              </Button>
            </div>
          </div>
        )
      ) : null}

      {/* Connected State -> Sleek Profile Card */}
      {effectiveStep === 'connected' ? (
        <div className="sen-mtproto-stage sen-mtproto-profile-card" data-testid="mtproto-stage-connected">
          <div className="sen-mtproto-profile-row">
            <div className="sen-mtproto-profile-identity">
              <div className="sen-mtproto-avatar" data-testid="mtproto-connected-avatar">
                {mtproto.avatarDataUrl ? (
                  <img
                    src={mtproto.avatarDataUrl}
                    alt={rawDisplayName}
                    className="sen-mtproto-avatar-img"
                  />
                ) : (
                  <span className="sen-mtproto-avatar-fallback" aria-hidden="true">
                    {initials}
                  </span>
                )}
              </div>
              <div className="sen-mtproto-profile-info">
                <div className="sen-mtproto-profile-name-row">
                  <span className="sen-mtproto-title" data-testid="mtproto-connected-account">
                    <bdi dir="ltr">{rawDisplayName}</bdi>
                  </span>
                  <span className="sen-mtproto-connected-pill">
                    <span
                      className="sen-mtproto-status-dot sen-mtproto-status-dot--connected"
                      aria-hidden="true"
                    />
                    <span>{copy.statusConnected}</span>
                  </span>
                </div>
                {subtitleLine ? (
                  <div className="sen-mtproto-profile-sub">
                    <bdi dir="ltr">{subtitleLine}</bdi>
                  </div>
                ) : null}
              </div>
            </div>
            <div className="sen-mtproto-actions">
              <Button
                size="sm"
                variant="secondary"
                icon={<RefreshIcon size={14} />}
                disabled={isBusy}
                data-testid="mtproto-switch-account-btn"
                onClick={() => {
                  void handleSwitchAccount();
                }}
              >
                {submittingAction === 'switch' ? copy.connectingText : tr.t('mtproto.switchAccount')}
              </Button>
              <Button
                size="sm"
                variant="destructive"
                icon={<LogOutIcon size={14} />}
                disabled={isBusy}
                data-testid="mtproto-logout-btn"
                onClick={() => {
                  void handleResetSession();
                }}
              >
                {submittingAction === 'logout' ? copy.connectingText : copy.logoutBtn}
              </Button>
            </div>
          </div>

          <div className="sen-mtproto-privacy-line" data-testid="mtproto-vault-status">
            <KeyVaultIcon size={13} />
            <span>{copy.privacyNote}</span>
          </div>
        </div>
      ) : null}

      {/* Explicit Fallback UI -> Never render a blank white void for unknown/unexpected stages */}
      {!isKnownStep ? (
        <div className="sen-mtproto-stage" data-testid="mtproto-stage-fallback">
          <div>
            <h4 className="sen-mtproto-title">{tr.t('mtproto.fallbackTitle')}</h4>
            <p className="sen-mtproto-desc">{tr.t('mtproto.offlineGuidance')}</p>
          </div>
          <div className="sen-mtproto-actions">
            <Button
              size="sm"
              variant="primary"
              icon={<LinkIcon size={14} />}
              disabled={isBusy}
              data-testid="mtproto-fallback-qr-btn"
              onClick={() => {
                phoneModeRef.current = false;
                autoQrStartedRef.current = true;
                setLocalPhoneStep(false);
                void executeMtprotoAction('qr', (b) => b.startMtprotoQrLogin());
              }}
            >
              {submittingAction === 'qr' ? copy.connectingText : copy.startQrBtn}
            </Button>
            <Button
              size="sm"
              variant="secondary"
              disabled={isBusy}
              data-testid="mtproto-fallback-phone-btn"
              onClick={() => {
                phoneModeRef.current = true;
                setLocalError(null);
                setLocalPhoneStep(true);
              }}
            >
              {copy.usePhoneInstead}
            </Button>
            <Button
              size="sm"
              variant="ghost"
              disabled={isBusy}
              data-testid="mtproto-reset-session-btn"
              onClick={() => {
                void handleResetSession();
              }}
            >
              {tr.t('mtproto.resetSession')}
            </Button>
          </div>
        </div>
      ) : null}
    </div>
  );
}
