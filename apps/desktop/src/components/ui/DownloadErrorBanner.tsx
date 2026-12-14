import type { SupportedLocale } from '@dictator-liberated/i18n';
import {
  describeDownloadFailure,
  type DownloadComponentKind,
} from '../../utils/downloadErrors';
import { RefreshIcon, WarningTriangleIcon } from './Icons';
import { Badge, Button } from './Primitives';

export interface DownloadErrorBannerProps {
  readonly component: DownloadComponentKind;
  readonly componentName?: string;
  readonly rawError: string | null | undefined;
  readonly locale: SupportedLocale;
  readonly attemptCount?: number;
  readonly compact?: boolean;
  readonly retrying?: boolean;
  readonly onRetry: () => void;
  readonly secondaryAction?: {
    readonly label: string;
    readonly onClick: () => void;
    readonly testId?: string;
  } | null;
  readonly testId?: string;
  readonly retryTestId?: string;
}

export function DownloadErrorBanner({
  component,
  componentName,
  rawError,
  locale,
  attemptCount,
  compact = false,
  retrying = false,
  onRetry,
  secondaryAction = null,
  testId,
  retryTestId,
}: DownloadErrorBannerProps) {
  const info = describeDownloadFailure({
    component,
    componentName,
    rawError,
    locale,
    attemptCount,
  });

  return (
    <div
      className={[
        'sen-download-error-banner',
        compact ? 'is-compact' : '',
      ]
        .filter(Boolean)
        .join(' ')}
      role="alert"
      data-testid={testId}
      data-error-reason={info.reason}
    >
      <div className="sen-download-error-head">
        <span className="sen-download-error-icon" aria-hidden="true">
          <WarningTriangleIcon size={compact ? 15 : 17} />
        </span>
        <div className="sen-download-error-head-text">
          <div className="sen-download-error-badges">
            <Badge tone="destructive">{info.statusBadge}</Badge>
            <Badge tone="warning">{info.reasonBadge}</Badge>
            {info.attemptLabel ? <Badge mono>{info.attemptLabel}</Badge> : null}
          </div>
          <div className="sen-download-error-title">{info.title}</div>
        </div>
        <div className="sen-download-error-actions">
          <Button
            size="sm"
            variant="primary"
            icon={<RefreshIcon size={14} />}
            disabled={retrying}
            data-testid={retryTestId}
            onClick={onRetry}
          >
            {info.retryLabel}
          </Button>
          {secondaryAction ? (
            <Button
              size="sm"
              variant="secondary"
              data-testid={secondaryAction.testId}
              onClick={secondaryAction.onClick}
            >
              {secondaryAction.label}
            </Button>
          ) : null}
        </div>
      </div>

      <p className="sen-download-error-summary">{info.summary}</p>

      {info.hints.length > 0 ? (
        <ul className="sen-download-error-hints">
          {info.hints.map((hint, idx) => (
            <li key={`${idx}-${hint.slice(0, 20)}`}>{hint}</li>
          ))}
        </ul>
      ) : null}

      {info.rawError ? (
        <details className="sen-download-error-details">
          <summary>{info.detailsLabel}</summary>
          <pre className="sen-download-error-raw">
            <bdi dir="ltr">{info.rawError}</bdi>
          </pre>
        </details>
      ) : null}
    </div>
  );
}
