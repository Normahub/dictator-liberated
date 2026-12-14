import { useEffect, useMemo, useRef, useState } from 'react';
import { createTranslator, type Translator } from '@dictator-liberated/i18n';
import { useMotion } from '../../theme';
import { isWindowBackgrounded } from '../../utils/windowVisibility';
import {
  CheckIcon,
  ExternalLinkIcon,
  ShieldCheckIcon,
} from './icons';
import type { PermissionGuideOverlayProps, PermissionTarget } from './types';

function getTargetCopy(
  target: PermissionTarget,
  tr: Translator,
): {
  readonly title: string;
  readonly steps: readonly string[];
  readonly buttonLabel: string;
} {
  const isRu = tr.locale === 'ru';
  switch (target) {
    case 'microphone':
      return {
        title: isRu ? 'Помощник доступа к микрофону' : 'Microphone Permission Assistant',
        steps: isRu
          ? [
              'Откройте системные настройки звука / микрофона и разрешите доступ для Dictator',
              'Выберите нужный микрофон по умолчанию при необходимости',
              'Вернитесь сюда для автоматического продолжения',
            ]
          : [
              'Open System Sound / Microphone settings -> allow input access for Dictator',
              'Select your default microphone if needed',
              'Return here to continue automatically',
            ],
        buttonLabel: tr.t('dictation.permissions.openOsSettings'),
      };
    case 'accessibility':
      return {
        title: tr.t('onboarding.guide.title'),
        steps: isRu
          ? [
              'Откройте системные разрешения ввода / универсального доступа',
              'Включите доступ к клавиатуре и вводу для Dictator',
              'Вернитесь сюда для автоматического перехода',
            ]
          : [
              'Open System Input / Accessibility permissions',
              'Enable system-wide keyboard & input access for Dictator',
              'Return here for 0.7s auto-advance',
            ],
        buttonLabel: tr.t('dictation.permissions.openOsSettings'),
      };
    case 'speech':
      return {
        title: isRu ? 'Помощник распознавания речи' : 'Speech Recognition Assistant',
        steps: isRu
          ? [
              'Локальный Whisper работает приватно внутри рабочей среды Dictator',
              'Доступ к облачным сервисам распознавания не требуется',
              'Вернитесь сюда для завершения настройки',
            ]
          : [
              'Local Whisper runs privately inside your Dictator workspace',
              'No external cloud speech permission is required',
              'Return here to finish setup',
            ],
        buttonLabel: tr.t('dictation.permissions.openOsSettings'),
      };
  }
}

export function PermissionGuideOverlay({
  visible,
  targetPermission = 'accessibility',
  granted = false,
  timeoutSeconds = 12,
  onOpenOsSettings,
  onAutoDismiss,
  onClose,
  locale = 'en',
}: PermissionGuideOverlayProps & { readonly locale?: string }) {
  const { reducedMotion } = useMotion();
  const tr = useMemo(() => createTranslator(locale), [locale]);
  const [secondsLeft, setSecondsLeft] = useState<number>(timeoutSeconds);
  const autoDismissFiredRef = useRef(false);

  useEffect(() => {
    setSecondsLeft(timeoutSeconds);
    autoDismissFiredRef.current = false;
  }, [timeoutSeconds, visible, targetPermission]);

  useEffect(() => {
    if (!visible || granted || secondsLeft <= 0) {
      return undefined;
    }

    const intervalId = window.setInterval(() => {
      if (isWindowBackgrounded()) return;
      setSecondsLeft((prev) => (prev <= 1 ? 0 : prev - 1));
    }, 1000);

    return () => {
      window.clearInterval(intervalId);
    };
  }, [visible, granted, secondsLeft]);

  useEffect(() => {
    if (!visible) {
      autoDismissFiredRef.current = false;
      return;
    }
    if ((granted || secondsLeft <= 0) && !autoDismissFiredRef.current) {
      autoDismissFiredRef.current = true;
      onAutoDismiss?.();
    }
  }, [visible, granted, secondsLeft, onAutoDismiss]);

  if (!visible) {
    return null;
  }

  const copy = getTargetCopy(targetPermission, tr);

  return (
    <aside
      className={`sen-perm-guide motion-panel ${reducedMotion ? 'is-reduced' : ''}`}
      data-layer="FloatingPermissionAssistant"
      data-testid="permission-guide-overlay"
      data-non-activating="true"
      data-target-permission={targetPermission}
      aria-label={copy.title}
    >
      <div className="sen-perm-guide-header">
        <div className="sen-perm-guide-title-row">
          <span className="sen-perm-guide-icon" aria-hidden="true">
            {granted ? <CheckIcon size={15} /> : <ShieldCheckIcon size={15} />}
          </span>
          <div>
            <h3 className="sen-perm-guide-title">{copy.title}</h3>
            <p className="sen-perm-guide-subtitle">
              {tr.t('onboarding.guide.badge')}
            </p>
          </div>
        </div>
        <span
          className="sen-ob-pill sen-ob-pill--mono"
          data-testid="permission-guide-countdown"
          aria-live="off"
        >
          {secondsLeft}s
        </span>
      </div>

      <ol className="sen-perm-guide-steps">
        {copy.steps.map((stepText, idx) => (
          <li key={stepText} className="sen-perm-guide-step">
            <span className="sen-perm-guide-step-num">{idx + 1}</span>
            <span>{stepText}</span>
          </li>
        ))}
      </ol>

      <div className="sen-perm-guide-actions">
        <button
          type="button"
          className="sen-ob-btn sen-ob-btn--primary sen-ob-btn--sm motion-snappy"
          data-testid="permission-guide-open-settings"
          onClick={() => {
            onOpenOsSettings?.(targetPermission);
          }}
        >
          <span>{copy.buttonLabel}</span>
          <ExternalLinkIcon size={13} />
        </button>
        {onClose ? (
          <button
            type="button"
            className="sen-ob-btn sen-ob-btn--ghost sen-ob-btn--sm motion-snappy"
            data-testid="permission-guide-dismiss"
            onClick={onClose}
          >
            {tr.t('dictation.wizard.hide')}
          </button>
        ) : null}
      </div>
    </aside>
  );
}
