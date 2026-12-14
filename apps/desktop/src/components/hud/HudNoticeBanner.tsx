import { useEffect, useMemo } from 'react';
import { createTranslator, type Translator } from '@dictator-liberated/i18n';
import { useMotion } from '../../theme';
import {
  AlertTriangleIcon,
  CheckCircleIcon,
  ClipboardNoticeIcon,
  FocusSwitchIcon,
  MonitorTargetIcon,
  ShieldNoticeIcon,
} from './icons';
import type { HudNoticeBannerProps, HudNoticeKind } from './types';

interface NoticeMeta {
  readonly title: string;
  readonly defaultDetail: string;
  readonly tone: 'info' | 'warning' | 'danger';
}

function getNoticeMeta(kind: HudNoticeKind, tr: Translator): NoticeMeta {
  switch (kind) {
    case 'copy-only':
      return {
        title: tr.t('hud.notice.copiedTitle'),
        defaultDetail: tr.t('hud.notice.copiedDesc'),
        tone: 'info',
      };
    case 'focus-moved':
      return {
        title: tr.t('hud.notice.focusMovedTitle'),
        defaultDetail: tr.t('hud.notice.focusMovedDesc'),
        tone: 'warning',
      };
    case 'secure-field':
      return {
        title: tr.t('hud.notice.secureFieldTitle'),
        defaultDetail: tr.t('hud.notice.secureFieldDesc'),
        tone: 'warning',
      };
    case 'vm-desktop':
      return {
        title: tr.t('hud.notice.vmDesktopTitle'),
        defaultDetail: tr.t('hud.notice.vmDesktopDesc'),
        tone: 'info',
      };
  }
}

function renderNoticeIcon(kind: HudNoticeKind) {
  switch (kind) {
    case 'copy-only':
      return <ClipboardNoticeIcon size={15} />;
    case 'focus-moved':
      return <FocusSwitchIcon size={15} />;
    case 'secure-field':
      return <ShieldNoticeIcon size={15} />;
    case 'vm-desktop':
      return <MonitorTargetIcon size={15} />;
  }
}

export function HudNoticeBanner({
  mode,
  noticeKind,
  noticeDetail,
  errorMessage,
  durationMs,
  onDismiss,
  locale = 'en',
}: HudNoticeBannerProps & { readonly locale?: string }) {
  const { reducedMotion } = useMotion();
  const tr = useMemo(() => createTranslator(locale), [locale]);
  const holdDurationMs = durationMs ?? (mode === 'error-silence' ? 600 : 2800);

  useEffect(() => {
    if (!onDismiss) {
      return undefined;
    }
    const timer = window.setTimeout(() => {
      onDismiss();
    }, holdDurationMs);
    return () => {
      window.clearTimeout(timer);
    };
  }, [holdDurationMs, onDismiss, mode, noticeKind]);

  if (mode === 'error-silence') {
    const cleanErr = errorMessage?.trim() ?? '';
    const isSilenceError =
      cleanErr.length === 0 || /no speech|silence|threshold|quiet|short/i.test(cleanErr);
    const isEngineError =
      !isSilenceError &&
      /whisper|engine|vm|workspace|model|transcrib|install|setup|ready/i.test(cleanErr);
    const title = isEngineError
      ? tr.t('hud.notice.engineNotReady')
      : isSilenceError
        ? tr.t('hud.preview.noSpeechDetected')
        : tr.t('hud.notice.unavailable');
    const detail = isSilenceError
      ? tr.t('hud.notice.speakClearlyHint')
      : cleanErr;

    return (
      <div
        className="sen-hud-notice sen-hud-notice--error motion-hud"
        data-layer="FloatingHudIndicator_Failed"
        data-testid="hud-notice-banner"
        data-notice-mode="error-silence"
        data-hold-ms={holdDurationMs}
        role="alert"
        aria-live="assertive"
      >
        <span className="sen-hud-notice-icon" aria-hidden="true">
          <AlertTriangleIcon size={16} />
        </span>
        <div className="sen-hud-notice-body">
          <span className="sen-hud-notice-title">{title}</span>
          <span className="sen-hud-notice-detail">{detail}</span>
        </div>
      </div>
    );
  }

  if (!noticeKind) {
    return (
      <div
        className="sen-hud-notice sen-hud-notice--success motion-hud"
        data-layer="FloatingHudIndicator_Done"
        data-testid="hud-notice-banner"
        data-notice-mode="inserted"
        role="status"
        aria-live="assertive"
      >
        <span className="sen-hud-notice-icon" aria-hidden="true">
          <CheckCircleIcon size={15} />
        </span>
        <div className="sen-hud-notice-body">
          <span className="sen-hud-notice-title">{tr.t('hud.notice.transcriptInserted')}</span>
        </div>
      </div>
    );
  }

  const meta = getNoticeMeta(noticeKind, tr);

  return (
    <div
      className={`sen-hud-notice sen-hud-notice--${meta.tone} motion-hud`}
      data-layer="TransientInsertionNoticeBanner"
      data-testid="hud-notice-banner"
      data-notice-mode="insertion"
      data-notice-kind={noticeKind}
      data-hold-ms={holdDurationMs}
      role="status"
      aria-live="assertive"
    >
      <span className="sen-hud-notice-icon" aria-hidden="true">
        {renderNoticeIcon(noticeKind)}
      </span>
      <div className="sen-hud-notice-body">
        <span className="sen-hud-notice-title">{meta.title}</span>
        <span className="sen-hud-notice-detail">{noticeDetail ?? meta.defaultDetail}</span>
      </div>
      <span
        className={`sen-hud-notice-timer ${reducedMotion ? 'is-reduced' : ''}`}
        style={{ '--notice-duration-ms': `${holdDurationMs}ms` } as React.CSSProperties}
        aria-hidden="true"
      />
    </div>
  );
}
