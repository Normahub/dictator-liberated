import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { getDirection, normalizeLocale, type SupportedLocale } from '@dictator-liberated/i18n';
import { useBridge, type MtprotoAccountStatus, type MtprotoAuthStep } from '../../bridge';
import { AiParticleOrb } from '../../screens/s02_home';
import { useMotion } from '../../theme';
import { LinkIcon } from '../ui';
import './mtproto.css';

interface CelebrationCopy {
  readonly connectedCaption: string;
  readonly telegramFallback: string;
  readonly dismissHint: string;
}

const CELEBRATION_COPY: Record<SupportedLocale, CelebrationCopy> = {
  en: {
    connectedCaption: 'Telegram Connected',
    telegramFallback: 'Telegram Account',
    dismissHint: 'Click anywhere or press Esc to continue',
  },
  ru: {
    connectedCaption: 'Telegram подключён',
    telegramFallback: 'Аккаунт Telegram',
    dismissHint: 'Нажмите в любом месте или Esc для продолжения',
  },
  uk: {
    connectedCaption: 'Telegram підключено',
    telegramFallback: 'Акаунт Telegram',
    dismissHint: 'Натисніть будь-де або Esc, щоб продовжити',
  },
  es: {
    connectedCaption: 'Telegram conectado',
    telegramFallback: 'Cuenta de Telegram',
    dismissHint: 'Haz clic en cualquier lugar o pulsa Esc para continuar',
  },
  it: {
    connectedCaption: 'Telegram connesso',
    telegramFallback: 'Account Telegram',
    dismissHint: 'Fai clic ovunque o premi Esc per continuare',
  },
  fa: {
    connectedCaption: 'تلگرام متصل شد',
    telegramFallback: 'حساب تلگرام',
    dismissHint: 'برای ادامه کلیک کنید یا کلید Esc را بزنید',
  },
};

const HOLD_DURATION_MS = 2400;
const EXIT_DURATION_MS = 350;
const REDUCED_HOLD_DURATION_MS = 1200;
const REDUCED_EXIT_DURATION_MS = 180;

type CelebrationPhase = 'hidden' | 'visible' | 'exiting';

type ExtendedMtprotoStatus = MtprotoAccountStatus & {
  readonly displayName?: string | null;
  readonly avatarDataUrl?: string | null;
};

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

export function TelegramLinkCelebration() {
  const { snapshot } = useBridge();
  const { reducedMotion } = useMotion();
  const locale = normalizeLocale(snapshot.locale);
  const dir = getDirection(locale);
  const copy = CELEBRATION_COPY[locale];

  const mtproto = snapshot.mtproto as ExtendedMtprotoStatus;
  const prevAuthStepRef = useRef<MtprotoAuthStep>(mtproto.authStep);
  const [phase, setPhase] = useState<CelebrationPhase>('hidden');
  const [avatarFailed, setAvatarFailed] = useState(false);

  // Trigger ONLY on a genuine live transition into 'connected' (never on cold startup)
  useEffect(() => {
    const prev = prevAuthStepRef.current;
    const next = mtproto.authStep;
    prevAuthStepRef.current = next;

    if (prev !== 'connected' && next === 'connected') {
      setAvatarFailed(false);
      setPhase('visible');
    } else if (next !== 'connected') {
      setPhase('hidden');
    }
  }, [mtproto.authStep]);

  const startExit = useCallback(() => {
    setPhase((current) => (current === 'visible' ? 'exiting' : current));
  }, []);

  // Auto-exit choreography (~2.4s hold + 350ms fade-out)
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
    }, exitMs);
    return () => {
      window.clearTimeout(exitTimer);
    };
  }, [phase, reducedMotion]);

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

  const accountTitle = useMemo(() => {
    const handle = mtproto.accountLabel?.trim();
    const display = mtproto.displayName?.trim();
    if (handle && handle.startsWith('@')) {
      return handle;
    }
    if (display) {
      return display;
    }
    if (handle) {
      return handle;
    }
    return copy.telegramFallback;
  }, [copy.telegramFallback, mtproto.accountLabel, mtproto.displayName]);

  const accountSubtitle = useMemo(() => {
    const handle = mtproto.accountLabel?.trim();
    const display = mtproto.displayName?.trim();
    if (handle && display && handle !== display) {
      return accountTitle === handle ? display : handle;
    }
    return null;
  }, [accountTitle, mtproto.accountLabel, mtproto.displayName]);

  const initials = useMemo(
    () => computeInitials(mtproto.displayName?.trim() || mtproto.accountLabel?.trim() || 'TG'),
    [mtproto.accountLabel, mtproto.displayName],
  );

  if (phase === 'hidden') {
    return null;
  }

  const showAvatarImg = Boolean(mtproto.avatarDataUrl) && !avatarFailed;

  const overlay = (
    <div
      className={`sen-tg-celebration${phase === 'exiting' ? ' is-exiting' : ''}`}
      dir={dir}
      lang={locale}
      role="dialog"
      aria-modal="true"
      aria-label={copy.connectedCaption}
      data-testid="telegram-link-celebration"
      data-phase={phase}
      data-reduced-motion={reducedMotion ? 'true' : 'false'}
      onClick={startExit}
    >
      <div className="sen-tg-celeb-inner">
        <div className="sen-tg-celeb-stage" dir="ltr">
          {/* Left node: Dictator AiParticleOrb */}
          <div className="sen-tg-celeb-node sen-tg-celeb-node--left">
            <div className="sen-tg-celeb-orb-wrap">
              <AiParticleOrb mode="ready" size={96} />
            </div>
            <span className="sen-tg-celeb-label">Dictator</span>
          </div>

          {/* Center link bridge */}
          <div className="sen-tg-celeb-bridge" aria-hidden="true">
            <span className="sen-tg-celeb-line" />
            <span className="sen-tg-celeb-pulse" />
            <span className="sen-tg-celeb-badge">
              <LinkIcon size={20} />
            </span>
          </div>

          {/* Right node: Linked Telegram account */}
          <div className="sen-tg-celeb-node sen-tg-celeb-node--right">
            <div className="sen-tg-celeb-avatar-ring">
              <div className="sen-tg-celeb-avatar">
                {showAvatarImg ? (
                  <img
                    src={mtproto.avatarDataUrl ?? ''}
                    alt={accountTitle}
                    className="sen-tg-celeb-avatar-img"
                    onError={() => {
                      setAvatarFailed(true);
                    }}
                  />
                ) : (
                  <span className="sen-tg-celeb-avatar-monogram" aria-hidden="true">
                    {initials}
                  </span>
                )}
              </div>
            </div>
            <span className="sen-tg-celeb-label">
              <bdi dir="ltr">{accountTitle}</bdi>
            </span>
            {accountSubtitle ? (
              <span className="sen-tg-celeb-sub">
                <bdi dir="ltr">{accountSubtitle}</bdi>
              </span>
            ) : null}
          </div>
        </div>

        <div className="sen-tg-celeb-caption-group">
          <div className="sen-tg-celeb-caption">
            <span className="sen-tg-celeb-caption-dot" aria-hidden="true" />
            <span>{copy.connectedCaption}</span>
          </div>
          <div className="sen-tg-celeb-hint">{copy.dismissHint}</div>
        </div>
      </div>
    </div>
  );

  if (typeof document !== 'undefined') {
    return createPortal(overlay, document.body);
  }
  return overlay;
}
