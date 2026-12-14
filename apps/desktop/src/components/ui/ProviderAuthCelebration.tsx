import { useCallback, useEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { getDirection, normalizeLocale, type SupportedLocale } from '@dictator-liberated/i18n';
import { useBridge, type ProviderAccount } from '../../bridge';
import { AiParticleOrb } from '../../screens/s02_home/AiParticleOrb';
import { useMotion } from '../../theme';
import { LinkIcon } from './Icons';
import { ProviderIcon, type ProviderIconId } from './ProviderIcon';
import './ui.css';

export const AUTH_CONFIRMED_EVENT = 'dictator-liberated:auth-confirmed';

export interface AuthConfirmedDetail {
  readonly providerId: string;
  readonly displayName: string;
  readonly authMethod: ProviderAccount['authMethod'];
  readonly maskedCredential?: string;
}

export interface AuthStatusCopy {
  readonly oauthSuccessTitle: string;
  readonly providerSuccessTitle: string;
  readonly readyHint: string;
  readonly signedInShort: string;
  readonly connectedShort: string;
  readonly signingInShort: string;
  readonly notSignedInShort: string;
  readonly activeAccountLabel: string;
  readonly authorizedWith: string;
  readonly connectedWith: string;
  readonly reconnectOAuth: string;
  readonly dismissHint: string;
  readonly dismissAria: string;
  readonly methodLabels: Record<ProviderAccount['authMethod'], string>;
}

const AUTH_STATUS_COPY: Record<SupportedLocale, AuthStatusCopy> = {
  en: {
    oauthSuccessTitle: 'Signed in',
    providerSuccessTitle: 'Provider connected',
    readyHint: 'Ready to use',
    signedInShort: 'Signed in',
    connectedShort: 'Connected',
    signingInShort: 'Signing in…',
    notSignedInShort: 'Not signed in',
    activeAccountLabel: 'Active account',
    authorizedWith: 'Signed in',
    connectedWith: 'Account connected',
    reconnectOAuth: 'Reconnect (OAuth)',
    dismissHint: 'Click anywhere or press Esc to continue',
    dismissAria: 'Dismiss notification',
    methodLabels: {
      'oauth-pkce': 'OAuth',
      'api-key': 'API Key',
      'local-loopback': 'Local',
      'custom-endpoint': 'Endpoint',
    },
  },
  ru: {
    oauthSuccessTitle: 'Авторизация выполнена',
    providerSuccessTitle: 'Провайдер подключён',
    readyHint: 'Можно работать',
    signedInShort: 'Авторизован',
    connectedShort: 'Подключён',
    signingInShort: 'Вход в браузере…',
    notSignedInShort: 'Не авторизован',
    activeAccountLabel: 'Активный аккаунт',
    authorizedWith: 'Вы авторизованы',
    connectedWith: 'Аккаунт подключён',
    reconnectOAuth: 'Войти заново (OAuth)',
    dismissHint: 'Нажмите в любом месте или Esc для продолжения',
    dismissAria: 'Закрыть уведомление',
    methodLabels: {
      'oauth-pkce': 'OAuth',
      'api-key': 'API-ключ',
      'local-loopback': 'Локальный',
      'custom-endpoint': 'Endpoint',
    },
  },
  uk: {
    oauthSuccessTitle: 'Авторизацію виконано',
    providerSuccessTitle: 'Провайдера підключено',
    readyHint: 'Можна працювати',
    signedInShort: 'Авторизовано',
    connectedShort: 'Підключено',
    signingInShort: 'Вхід у браузері…',
    notSignedInShort: 'Не авторизовано',
    activeAccountLabel: 'Активний акаунт',
    authorizedWith: 'Ви авторизовані',
    connectedWith: 'Акаунт підключено',
    reconnectOAuth: 'Увійти знову (OAuth)',
    dismissHint: 'Натисніть будь-де або Esc, щоб продовжити',
    dismissAria: 'Закрити сповіщення',
    methodLabels: {
      'oauth-pkce': 'OAuth',
      'api-key': 'API-ключ',
      'local-loopback': 'Локальний',
      'custom-endpoint': 'Endpoint',
    },
  },
  es: {
    oauthSuccessTitle: 'Sesión iniciada',
    providerSuccessTitle: 'Proveedor conectado',
    readyHint: 'Listo para usar',
    signedInShort: 'Conectado',
    connectedShort: 'Conectado',
    signingInShort: 'Iniciando sesión…',
    notSignedInShort: 'Sin iniciar sesión',
    activeAccountLabel: 'Cuenta activa',
    authorizedWith: 'Sesión iniciada',
    connectedWith: 'Cuenta conectada',
    reconnectOAuth: 'Reconectar (OAuth)',
    dismissHint: 'Haz clic en cualquier lugar o pulsa Esc para continuar',
    dismissAria: 'Cerrar notificación',
    methodLabels: {
      'oauth-pkce': 'OAuth',
      'api-key': 'Clave API',
      'local-loopback': 'Local',
      'custom-endpoint': 'Endpoint',
    },
  },
  it: {
    oauthSuccessTitle: 'Accesso effettuato',
    providerSuccessTitle: 'Provider connesso',
    readyHint: 'Pronto all’uso',
    signedInShort: 'Connesso',
    connectedShort: 'Connesso',
    signingInShort: 'Accesso in corso…',
    notSignedInShort: 'Non connesso',
    activeAccountLabel: 'Account attivo',
    authorizedWith: 'Accesso effettuato',
    connectedWith: 'Account connesso',
    reconnectOAuth: 'Riconnetti (OAuth)',
    dismissHint: 'Fai clic ovunque o premi Esc per continuare',
    dismissAria: 'Chiudi notifica',
    methodLabels: {
      'oauth-pkce': 'OAuth',
      'api-key': 'Chiave API',
      'local-loopback': 'Locale',
      'custom-endpoint': 'Endpoint',
    },
  },
  fa: {
    oauthSuccessTitle: 'ورود با موفقیت انجام شد',
    providerSuccessTitle: 'ارائه‌دهنده متصل شد',
    readyHint: 'آماده استفاده',
    signedInShort: 'وارد شده',
    connectedShort: 'متصل',
    signingInShort: 'در حال ورود…',
    notSignedInShort: 'وارد نشده',
    activeAccountLabel: 'حساب فعال',
    authorizedWith: 'وارد شده‌اید',
    connectedWith: 'حساب متصل است',
    reconnectOAuth: 'اتصال مجدد (OAuth)',
    dismissHint: 'برای ادامه کلیک کنید یا کلید Esc را بزنید',
    dismissAria: 'بستن اعلان',
    methodLabels: {
      'oauth-pkce': 'OAuth',
      'api-key': 'کلید API',
      'local-loopback': 'محلی',
      'custom-endpoint': 'Endpoint',
    },
  },
};

export function getAuthStatusCopy(locale: SupportedLocale | string): AuthStatusCopy {
  return AUTH_STATUS_COPY[normalizeLocale(locale)];
}

export function resolveAuthProviderIcon(kindOrId: string | null | undefined): ProviderIconId {
  switch ((kindOrId ?? '').toLowerCase()) {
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
      return 'lmstudio';
    default:
      return 'custom';
  }
}

const HOLD_DURATION_MS = 2400;
const EXIT_DURATION_MS = 350;
const REDUCED_HOLD_DURATION_MS = 1200;
const REDUCED_EXIT_DURATION_MS = 180;

type CelebrationPhase = 'hidden' | 'visible' | 'exiting';

interface ActiveConfirmation {
  readonly id: number;
  readonly providerId: string;
  readonly providerIcon: ProviderIconId;
  readonly displayName: string;
  readonly authMethod: ProviderAccount['authMethod'];
  readonly maskedCredential?: string;
}

interface PrevAuthState {
  readonly oauthPending: boolean;
  readonly connectedIds: Set<string>;
}

export function ProviderAuthCelebration() {
  const { snapshot } = useBridge();
  const { reducedMotion } = useMotion();
  const locale = normalizeLocale(snapshot.locale);
  const dir = getDirection(locale);
  const copy = getAuthStatusCopy(locale);

  const prevRef = useRef<PrevAuthState>({
    oauthPending: snapshot.models.oauthPending,
    connectedIds: new Set(
      snapshot.models.accounts.filter((a) => a.connected).map((a) => a.id),
    ),
  });
  const seqRef = useRef<number>(0);

  const [phase, setPhase] = useState<CelebrationPhase>('hidden');
  const [confirmation, setConfirmation] = useState<ActiveConfirmation | null>(null);

  // Trigger ONLY on a live transition into authorized/connected (never on cold startup)
  useEffect(() => {
    const prev = prevRef.current;
    const nextOauthPending = snapshot.models.oauthPending;
    const nextConnected = snapshot.models.accounts.filter((a) => a.connected);
    const nextConnectedIds = new Set(nextConnected.map((a) => a.id));

    let newlyAuthorized: ProviderAccount | undefined;

    if (prev.oauthPending && !nextOauthPending) {
      newlyAuthorized =
        nextConnected.find((a) => a.id === snapshot.models.activeProviderId) ??
        nextConnected.find((a) => a.id === 'normahub' || a.kind === 'normahub') ??
        nextConnected[0];
    }

    if (!newlyAuthorized) {
      newlyAuthorized = nextConnected.find((a) => !prev.connectedIds.has(a.id));
    }

    prevRef.current = {
      oauthPending: nextOauthPending,
      connectedIds: nextConnectedIds,
    };

    if (newlyAuthorized) {
      seqRef.current += 1;
      const detail: AuthConfirmedDetail = {
        providerId: newlyAuthorized.id,
        displayName: newlyAuthorized.displayName,
        authMethod: newlyAuthorized.authMethod,
        maskedCredential: newlyAuthorized.maskedCredential,
      };
      setConfirmation({
        id: seqRef.current,
        providerId: newlyAuthorized.id,
        providerIcon: resolveAuthProviderIcon(newlyAuthorized.kind || newlyAuthorized.id),
        displayName: newlyAuthorized.displayName,
        authMethod: newlyAuthorized.authMethod,
        maskedCredential: newlyAuthorized.maskedCredential,
      });
      setPhase('visible');

      if (typeof window !== 'undefined') {
        window.dispatchEvent(new CustomEvent<AuthConfirmedDetail>(AUTH_CONFIRMED_EVENT, { detail }));
      }
    }
  }, [snapshot.models.accounts, snapshot.models.activeProviderId, snapshot.models.oauthPending]);

  const startExit = useCallback(() => {
    setPhase((current) => (current === 'visible' ? 'exiting' : current));
  }, []);

  // Auto-exit choreography (~2.4s hold + 350ms fade-out, matching TelegramLinkCelebration)
  useEffect(() => {
    if (phase === 'hidden') {
      return undefined;
    }
    if (phase === 'visible') {
      const holdMs = reducedMotion ? REDUCED_HOLD_DURATION_MS : HOLD_DURATION_MS;
      const timer = window.setTimeout(() => {
        setPhase('exiting');
      }, holdMs);
      return () => {
        window.clearTimeout(timer);
      };
    }
    const exitMs = reducedMotion ? REDUCED_EXIT_DURATION_MS : EXIT_DURATION_MS;
    const exitTimer = window.setTimeout(() => {
      setPhase('hidden');
      setConfirmation(null);
    }, exitMs);
    return () => {
      window.clearTimeout(exitTimer);
    };
  }, [phase, confirmation?.id, reducedMotion]);

  // Early dismiss with Escape
  useEffect(() => {
    if (phase === 'hidden') {
      return undefined;
    }
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        startExit();
      }
    };
    window.addEventListener('keydown', handleKeyDown);
    return () => {
      window.removeEventListener('keydown', handleKeyDown);
    };
  }, [phase, startExit]);

  if (phase === 'hidden' || !confirmation) {
    return null;
  }

  // Keep confirmation metadata fresh if authMethod updates right after connect (e.g. OAuth finish)
  const liveAccount = snapshot.models.accounts.find((a) => a.id === confirmation.providerId);
  const resolvedAuthMethod = liveAccount?.authMethod ?? confirmation.authMethod;
  const resolvedMasked = liveAccount?.maskedCredential ?? confirmation.maskedCredential;
  const isOAuth = resolvedAuthMethod === 'oauth-pkce';
  const heading = isOAuth ? copy.oauthSuccessTitle : copy.providerSuccessTitle;
  const methodLabel = copy.methodLabels[resolvedAuthMethod] ?? 'OAuth';
  const subtitle = resolvedMasked ? `${methodLabel} · ${resolvedMasked}` : methodLabel;

  const overlay = (
    <div
      key={confirmation.id}
      className={`sen-auth-celebration${phase === 'exiting' ? ' is-exiting' : ''}`}
      dir={dir}
      lang={locale}
      role="dialog"
      aria-modal="true"
      aria-label={heading}
      data-testid="provider-auth-celebration"
      data-phase={phase}
      data-provider-id={confirmation.providerId}
      data-reduced-motion={reducedMotion ? 'true' : 'false'}
      onClick={startExit}
    >
      <div className="sen-auth-celeb-inner">
        <div className="sen-auth-celeb-stage" dir="ltr">
          {/* Left node: Dictator AiParticleOrb */}
          <div className="sen-auth-celeb-node sen-auth-celeb-node--left">
            <div className="sen-auth-celeb-orb-wrap">
              <AiParticleOrb mode="ready" size={96} />
            </div>
            <span className="sen-auth-celeb-label">Dictator</span>
          </div>

          {/* Center link bridge */}
          <div className="sen-auth-celeb-bridge" aria-hidden="true">
            <span className="sen-auth-celeb-line" />
            <span className="sen-auth-celeb-pulse" />
            <span className="sen-auth-celeb-badge">
              <LinkIcon size={20} />
            </span>
          </div>

          {/* Right node: Authorized Provider / Account */}
          <div className="sen-auth-celeb-node sen-auth-celeb-node--right">
            <div className="sen-auth-celeb-provider-ring">
              <div className="sen-auth-celeb-provider-circle">
                <ProviderIcon provider={confirmation.providerIcon} size={40} />
              </div>
              <span className="sen-auth-celeb-check-corner" aria-hidden="true">
                <svg
                  width="12"
                  height="12"
                  viewBox="0 0 14 14"
                  fill="none"
                  stroke="currentColor"
                  strokeWidth="2.4"
                  strokeLinecap="round"
                  strokeLinejoin="round"
                >
                  <path className="sen-auth-celeb-check-path" d="M2.5 7.4L5.6 10.5L11.5 3.8" />
                </svg>
              </span>
            </div>
            <span className="sen-auth-celeb-label">
              <bdi dir="ltr">{confirmation.displayName}</bdi>
            </span>
            <span className="sen-auth-celeb-sub">
              <bdi dir="ltr">{subtitle}</bdi>
            </span>
          </div>
        </div>

        <div className="sen-auth-celeb-caption-group">
          <div className="sen-auth-celeb-caption">
            <span className="sen-auth-celeb-caption-dot" aria-hidden="true" />
            <span>
              {heading} · {copy.readyHint}
            </span>
          </div>
          <div className="sen-auth-celeb-hint">{copy.dismissHint}</div>
        </div>
      </div>
    </div>
  );

  if (typeof document === 'undefined' || !document.body) {
    return overlay;
  }
  return createPortal(overlay, document.body);
}
