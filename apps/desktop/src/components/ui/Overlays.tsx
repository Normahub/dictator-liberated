import {
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type ReactNode,
} from 'react';
import { createTranslator, normalizeLocale } from '@dictator-liberated/i18n';
import { createPortal } from 'react-dom';
import {
  CheckCircleIcon,
  CheckIcon,
  CloseXIcon,
  ComputerVmIcon,
  FolderIcon,
  GlobeIcon,
  InfoCircleIcon,
  PluginPuzzleIcon,
  SearchIcon,
  ShieldAlertIcon,
  TelegramPaperPlaneIcon,
  TerminalIcon,
  WarningTriangleIcon,
} from './Icons';
import type { TelegramActionPreview } from '../../bridge/types';
import { Badge, Button } from './Primitives';
import './ui.css';

/* ============================================================================
 * ModalSheet
 * ============================================================================ */

export interface ModalSheetProps {
  readonly open: boolean;
  readonly title: string;
  readonly onClose: () => void;
  readonly children: ReactNode;
  readonly footer?: ReactNode;
  readonly headerBadge?: ReactNode;
  readonly inline?: boolean;
  readonly maxWidthPx?: number;
  readonly 'data-testid'?: string;
}

export function ModalSheet({
  open,
  title,
  onClose,
  children,
  footer,
  headerBadge,
  inline = false,
  maxWidthPx = 540,
  'data-testid': dataTestId,
}: ModalSheetProps) {
  const tr = createTranslator(
    normalizeLocale(
      (typeof document !== 'undefined' ? document.documentElement.getAttribute('lang') : null) ||
        'en',
    ),
  );
  const sheetRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!open || inline) return undefined;
    const onWindowKey = (evt: globalThis.KeyboardEvent) => {
      if (evt.key === 'Escape') {
        evt.preventDefault();
        evt.stopPropagation();
        onClose();
      }
    };
    window.addEventListener('keydown', onWindowKey, true);
    return () => {
      window.removeEventListener('keydown', onWindowKey, true);
    };
  }, [open, inline, onClose]);

  if (!open) {
    return null;
  }

  const content = (
    <div
      className={['sen-modal-backdrop', inline ? 'sen-modal-backdrop--inline' : '']
        .filter(Boolean)
        .join(' ')}
      onMouseDown={(e) => {
        if (!inline && e.target === e.currentTarget) {
          onClose();
        }
      }}
    >
      <div
        ref={sheetRef}
        role="dialog"
        aria-modal={!inline}
        aria-label={title}
        tabIndex={-1}
        className="sen-modal-sheet"
        style={{ maxWidth: maxWidthPx }}
        data-testid={dataTestId}
        onKeyDown={(e) => {
          if (e.key === 'Escape') {
            e.preventDefault();
            e.stopPropagation();
            onClose();
          }
        }}
      >
        <div className="sen-modal-header">
          <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap', flex: '1 1 auto', minWidth: 0 }}>
            <h2 className="sen-modal-title">{title}</h2>
            {headerBadge}
          </div>
          <Button variant="ghost" size="sm" aria-label={tr.t('overlays.closeModal')} onClick={onClose}>
            <CloseXIcon size={15} />
          </Button>
        </div>

        <div style={{ display: 'flex', flexDirection: 'column', gap: 12, minWidth: 0 }}>{children}</div>

        {footer ? <div className="sen-modal-footer">{footer}</div> : null}
      </div>
    </div>
  );

  if (!inline && typeof document !== 'undefined' && document.body) {
    return createPortal(content, document.body);
  }
  return content;
}

/* ============================================================================
 * ConfirmDialog — Security Invariant: Return/Enter NEVER approves; Escape declines
 * ============================================================================ */

export interface ConfirmDialogProps {
  readonly open: boolean;
  readonly title: string;
  readonly toolLabel: string;
  readonly callerOrigin?: string;
  readonly detailBody: string;
  readonly telegramPreview?: TelegramActionPreview | null;
  readonly floatingOverlay?: boolean;
  readonly allowRemember?: boolean;
  readonly approveLabel?: string;
  readonly declineLabel?: string;
  readonly destructive?: boolean;
  readonly inline?: boolean;
  readonly onApprove: (rememberAlways: boolean) => void;
  readonly onDecline: () => void;
  readonly 'data-testid'?: string;
}

function getRecipientInitials(name: string): string {
  const parts = name.trim().split(/\s+/).filter(Boolean);
  if (parts.length >= 2) {
    return `${parts[0]?.[0] ?? ''}${parts[1]?.[0] ?? ''}`.toUpperCase();
  }
  return (name.trim().slice(0, 2) || 'TG').toUpperCase();
}

type ApprovalTargetIconKind =
  | 'telegram'
  | 'terminal'
  | 'files'
  | 'browser'
  | 'computer'
  | 'mcp'
  | 'shield';

interface ApprovalTargetInfo {
  readonly label: string;
  readonly sublabel?: string;
  readonly iconKind: ApprovalTargetIconKind;
}

function resolveApprovalTarget(
  toolLabel: string,
  title: string,
  telegramPreview: TelegramActionPreview | null,
): ApprovalTargetInfo {
  if (telegramPreview) {
    return {
      label: telegramPreview.recipientName,
      sublabel: telegramPreview.recipientUsername ?? 'Telegram',
      iconKind: 'telegram',
    };
  }
  const combined = `${toolLabel} ${title}`.toLowerCase();
  const cleanTool = toolLabel.trim();
  if (/terminal|shell|bash|exec|command|script/.test(combined)) {
    return {
      label: 'Terminal',
      sublabel: cleanTool || undefined,
      iconKind: 'terminal',
    };
  }
  if (/file|write|edit|read|dir|folder|path|patch/.test(combined)) {
    return {
      label: 'Files',
      sublabel: cleanTool || undefined,
      iconKind: 'files',
    };
  }
  if (/browser|web|http|url|link|fetch|search/.test(combined)) {
    return {
      label: 'Browser',
      sublabel: cleanTool || undefined,
      iconKind: 'browser',
    };
  }
  if (/telegram|tg_/.test(combined)) {
    return {
      label: 'Telegram',
      sublabel: cleanTool || undefined,
      iconKind: 'telegram',
    };
  }
  if (/vm|desktop|computer|host/.test(combined)) {
    return {
      label: 'Computer',
      sublabel: cleanTool || undefined,
      iconKind: 'computer',
    };
  }
  if (/mcp|plugin|tool/.test(combined)) {
    return {
      label: cleanTool || 'App',
      iconKind: 'mcp',
    };
  }
  return {
    label: cleanTool || 'App',
    iconKind: 'shield',
  };
}

function renderApprovalTargetIcon(kind: ApprovalTargetIconKind): ReactNode {
  switch (kind) {
    case 'terminal':
      return <TerminalIcon size={24} />;
    case 'files':
      return <FolderIcon size={24} />;
    case 'browser':
      return <GlobeIcon size={24} />;
    case 'computer':
      return <ComputerVmIcon size={24} />;
    case 'telegram':
      return <TelegramPaperPlaneIcon size={24} />;
    case 'mcp':
      return <PluginPuzzleIcon size={24} />;
    default:
      return <ShieldAlertIcon size={24} />;
  }
}

export function ConfirmDialog({
  open,
  title,
  toolLabel,
  callerOrigin,
  detailBody,
  telegramPreview = null,
  floatingOverlay = false,
  allowRemember = true,
  approveLabel,
  declineLabel,
  destructive = false,
  inline = false,
  onApprove,
  onDecline,
  'data-testid': dataTestId,
}: ConfirmDialogProps) {
  const [remember, setRemember] = useState(false);
  const declineBtnRef = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    if (open) {
      setRemember(false);
      if (!inline) {
        declineBtnRef.current?.focus();
      }
    }
  }, [open, inline, title, detailBody]);

  useEffect(() => {
    if (!open || inline) return undefined;
    const onWindowKey = (evt: globalThis.KeyboardEvent) => {
      if (evt.key === 'Escape') {
        evt.preventDefault();
        evt.stopPropagation();
        onDecline();
      }
    };
    window.addEventListener('keydown', onWindowKey, true);
    return () => {
      window.removeEventListener('keydown', onWindowKey, true);
    };
  }, [open, inline, onDecline]);

  if (!open) {
    return null;
  }

  const lineCount = detailBody.split('\n').length;
  const needsScroll = detailBody.length > 500 || lineCount > 6;
  const showRemember = allowRemember;

  const handleDialogKeyDown = (evt: KeyboardEvent<HTMLDivElement>) => {
    if (evt.key === 'Escape') {
      evt.preventDefault();
      evt.stopPropagation();
      onDecline();
      return;
    }
    // Security invariant: Return/Enter MUST NEVER trigger Approve
    if (evt.key === 'Enter') {
      evt.preventDefault();
      evt.stopPropagation();
    }
  };

  const tr = createTranslator(
    normalizeLocale(
      (typeof document !== 'undefined' ? document.documentElement.getAttribute('lang') : null) ||
        'en',
    ),
  );
  const isTelegramSendAction = Boolean(
    telegramPreview &&
      /send_message|send_personal_message|send message/i.test(
        `${toolLabel} ${telegramPreview.actionLabel}`,
      ),
  );
  const effectiveApproveLabel =
    approveLabel ??
    (floatingOverlay
      ? isTelegramSendAction
        ? tr.t('overlays.approveAndSend')
        : tr.t('common.approve')
      : isTelegramSendAction
        ? tr.t('overlays.approveAndSend')
        : tr.t('overlays.approveAction'));
  const effectiveDeclineLabel =
    declineLabel ?? (floatingOverlay ? tr.t('common.deny') : tr.t('common.decline'));

  if (floatingOverlay) {
    const target = resolveApprovalTarget(toolLabel, title, telegramPreview);
    return (
      <div
        className={['sen-confirm-floating-wrap', inline ? 'sen-modal-backdrop--inline' : '']
          .filter(Boolean)
          .join(' ')}
      >
        <div
          role="alertdialog"
          aria-modal={!inline}
          aria-label={title}
          tabIndex={-1}
          className="sen-confirm-floating-stack"
          data-testid={dataTestId ?? 'confirm-dialog'}
          onKeyDown={handleDialogKeyDown}
        >
          <div className="sen-modal-sheet is-floating-overlay">
            <div className="sen-confirm-card-header" data-testid="confirm-visual-bridge">
              <div className="sen-confirm-card-identity">
                <span className="sen-confirm-card-avatar-wrap">
                  {telegramPreview ? (
                    <>
                      {telegramPreview.recipientAvatarDataUrl ? (
                        <img
                          src={telegramPreview.recipientAvatarDataUrl}
                          alt={telegramPreview.recipientName}
                          className="sen-confirm-card-avatar"
                          data-testid="confirm-tg-avatar"
                        />
                      ) : (
                        <span
                          className="sen-confirm-card-avatar is-fallback"
                          data-testid="confirm-tg-avatar-fallback"
                        >
                          {getRecipientInitials(telegramPreview.recipientName)}
                        </span>
                      )}
                      <span className="sen-confirm-target-subbadge" aria-hidden="true">
                        <TelegramPaperPlaneIcon size={10} />
                      </span>
                    </>
                  ) : (
                    <span
                      className={`sen-confirm-card-icon is-${target.iconKind}`}
                      data-testid="confirm-target-icon"
                    >
                      {renderApprovalTargetIcon(target.iconKind)}
                    </span>
                  )}
                </span>

                <div className="sen-confirm-card-meta">
                  {telegramPreview ? (
                    <>
                      <span className="sen-confirm-card-name" data-testid="confirm-tg-recipient-name">
                        {telegramPreview.recipientName}
                      </span>
                      {telegramPreview.recipientUsername ? (
                        <span
                          className="sen-confirm-card-sub"
                          data-testid="confirm-tg-recipient-username"
                        >
                          {telegramPreview.recipientUsername}
                        </span>
                      ) : null}
                    </>
                  ) : (
                    <>
                      <span className="sen-confirm-card-name" data-testid="confirm-target-name">
                        {target.label}
                      </span>
                      {target.sublabel && target.sublabel !== target.label ? (
                        <span className="sen-confirm-card-sub">{target.sublabel}</span>
                      ) : null}
                    </>
                  )}
                </div>
              </div>

              <span className="sen-confirm-action-pill">
                {telegramPreview ? telegramPreview.actionLabel : title}
              </span>
            </div>

            {telegramPreview ? (
              <div className="sen-confirm-tg-card" data-testid="confirm-telegram-preview">
                <div
                  className={['sen-confirm-tg-bubble', needsScroll ? 'is-scrollable' : '']
                    .filter(Boolean)
                    .join(' ')}
                  data-testid="confirm-detail-box"
                  data-scrollable={needsScroll ? 'true' : 'false'}
                >
                  <bdi dir="auto">{telegramPreview.messageText ?? detailBody}</bdi>
                </div>
              </div>
            ) : (
              <div
                className={['sen-confirm-detail-box', needsScroll ? 'is-scrollable' : '']
                  .filter(Boolean)
                  .join(' ')}
                data-testid="confirm-detail-box"
                data-scrollable={needsScroll ? 'true' : 'false'}
              >
                <bdi dir="ltr">{detailBody}</bdi>
              </div>
            )}

            {showRemember ? (
              <label className="sen-confirm-remember-row">
                <input
                  type="checkbox"
                  checked={remember}
                  onChange={(e) => {
                    setRemember(e.target.checked);
                  }}
                />
                <span>{tr.t('overlays.alwaysAllowInChat')}</span>
              </label>
            ) : null}

            <div className="sen-confirm-floating-actions">
              <Button
                variant={destructive ? 'destructive' : 'primary'}
                icon={
                  isTelegramSendAction ? <TelegramPaperPlaneIcon size={14} /> : <CheckIcon size={14} />
                }
                data-testid="confirm-approve-btn"
                onKeyDown={(e) => {
                  if (e.key === 'Enter') {
                    e.preventDefault();
                    e.stopPropagation();
                  }
                }}
                onClick={() => {
                  onApprove(showRemember ? remember : false);
                }}
              >
                {effectiveApproveLabel}
              </Button>
              <Button
                ref={declineBtnRef}
                variant="secondary"
                data-testid="confirm-decline-btn"
                onClick={onDecline}
              >
                {effectiveDeclineLabel}
              </Button>
            </div>
          </div>
        </div>
      </div>
    );
  }

  const content = (
    <div
      className={['sen-modal-backdrop', inline ? 'sen-modal-backdrop--inline' : '']
        .filter(Boolean)
        .join(' ')}
      onMouseDown={(evt) => {
        if (!inline && evt.target === evt.currentTarget) {
          onDecline();
        }
      }}
    >
      <div
        role="alertdialog"
        aria-modal={!inline}
        aria-label={title}
        tabIndex={-1}
        className="sen-modal-sheet"
        data-testid={dataTestId ?? 'confirm-dialog'}
        onKeyDown={handleDialogKeyDown}
      >
        <div className="sen-modal-header">
          <div style={{ display: 'flex', alignItems: 'center', gap: 9 }}>
            <span
              className="sen-confirm-header-icon"
              style={{
                color: telegramPreview
                  ? '#2AABEE'
                  : destructive
                    ? 'var(--accent-destructive)'
                    : 'var(--accent-warning)',
              }}
            >
              {telegramPreview ? (
                <TelegramPaperPlaneIcon size={17} />
              ) : (
                <ShieldAlertIcon size={18} />
              )}
            </span>
            <h2 className="sen-modal-title">{title}</h2>
          </div>
        </div>

        {telegramPreview ? (
          <div className="sen-confirm-tg-card" data-testid="confirm-telegram-preview">
            <div className="sen-confirm-tg-recipient">
              {telegramPreview.recipientAvatarDataUrl ? (
                <img
                  src={telegramPreview.recipientAvatarDataUrl}
                  alt={telegramPreview.recipientName}
                  className="sen-confirm-tg-avatar"
                  data-testid="confirm-tg-avatar"
                />
              ) : (
                <span
                  className="sen-confirm-tg-avatar is-fallback"
                  data-testid="confirm-tg-avatar-fallback"
                >
                  {getRecipientInitials(telegramPreview.recipientName)}
                </span>
              )}
              <div className="sen-confirm-tg-recipient-meta">
                <span className="sen-confirm-tg-name" data-testid="confirm-tg-recipient-name">
                  {telegramPreview.recipientName}
                </span>
                {telegramPreview.recipientUsername ? (
                  <span
                    className="sen-confirm-tg-username"
                    data-testid="confirm-tg-recipient-username"
                  >
                    {telegramPreview.recipientUsername}
                  </span>
                ) : null}
              </div>
            </div>

            {telegramPreview.messageText ? (
              <div
                className={['sen-confirm-tg-bubble', needsScroll ? 'is-scrollable' : '']
                  .filter(Boolean)
                  .join(' ')}
                data-testid="confirm-detail-box"
                data-scrollable={needsScroll ? 'true' : 'false'}
              >
                <bdi dir="auto">{telegramPreview.messageText}</bdi>
              </div>
            ) : null}
          </div>
        ) : (
          <>
            <div style={{ fontSize: 12.5, color: 'var(--text-secondary)' }}>
              <strong>{toolLabel}</strong>
              {callerOrigin ? <span> · Caller: {callerOrigin}</span> : null}
            </div>

            <div
              className={['sen-confirm-detail-box', needsScroll ? 'is-scrollable' : '']
                .filter(Boolean)
                .join(' ')}
              data-testid="confirm-detail-box"
              data-scrollable={needsScroll ? 'true' : 'false'}
            >
              <bdi dir="ltr">{detailBody}</bdi>
            </div>
          </>
        )}

        {showRemember ? (
          <label className="sen-confirm-remember-row">
            <input
              type="checkbox"
              checked={remember}
              onChange={(e) => {
                setRemember(e.target.checked);
              }}
            />
            <span>{tr.t('overlays.alwaysAllowInChat')}</span>
          </label>
        ) : null}

        <div className="sen-modal-footer" style={{ justifyContent: 'space-between' }}>
          <span style={{ fontSize: 11.5, color: 'var(--text-muted)' }}>
            Return/Enter never approves · Escape declines
          </span>
          <div style={{ display: 'inline-flex', gap: 8 }}>
            <Button
              ref={declineBtnRef}
              variant="secondary"
              data-testid="confirm-decline-btn"
              onClick={onDecline}
            >
              {effectiveDeclineLabel}
            </Button>
            <Button
              variant={destructive ? 'destructive' : 'primary'}
              icon={telegramPreview ? <TelegramPaperPlaneIcon size={14} /> : <CheckIcon size={14} />}
              data-testid="confirm-approve-btn"
              onKeyDown={(e) => {
                if (e.key === 'Enter') {
                  e.preventDefault();
                  e.stopPropagation();
                }
              }}
              onClick={() => {
                onApprove(showRemember ? remember : false);
              }}
            >
              {effectiveApproveLabel}
            </Button>
          </div>
        </div>
      </div>
    </div>
  );

  if (!inline && typeof document !== 'undefined' && document.body) {
    return createPortal(content, document.body);
  }
  return content;
}

/* ============================================================================
 * SearchablePicker — Multi-word Filter + Return Selects Single Match
 * ============================================================================ */

export interface SearchablePickerItem<T extends string = string> {
  readonly id: T;
  readonly label: string;
  readonly keywords?: string;
  readonly badge?: string;
}

export interface SearchablePickerProps<T extends string = string> {
  readonly open: boolean;
  readonly title: string;
  readonly items: readonly SearchablePickerItem<T>[];
  readonly selectedId?: T;
  readonly placeholder?: string;
  readonly inline?: boolean;
  readonly onSelect: (id: T) => void;
  readonly onClose: () => void;
  readonly 'data-testid'?: string;
}

export function SearchablePicker<T extends string = string>({
  open,
  title,
  items,
  selectedId,
  placeholder,
  inline = false,
  onSelect,
  onClose,
  'data-testid': dataTestId,
}: SearchablePickerProps<T>) {
  const tr = createTranslator(
    normalizeLocale(
      (typeof document !== 'undefined' ? document.documentElement.getAttribute('lang') : null) ||
        'en',
    ),
  );
  const effectivePlaceholder = placeholder ?? tr.t('overlays.filterOptionsPlaceholder');
  const [query, setQuery] = useState('');
  const [highlightIndex, setHighlightIndex] = useState(0);

  const filtered = useMemo(() => {
    const tokens = query
      .trim()
      .toLowerCase()
      .split(/\s+/)
      .filter(Boolean);
    if (tokens.length === 0) return items;
    return items.filter((item) => {
      const hay = `${item.label} ${item.id} ${item.keywords ?? ''}`.toLowerCase();
      return tokens.every((tok) => hay.includes(tok));
    });
  }, [items, query]);

  useEffect(() => {
    if (open) {
      setQuery('');
      setHighlightIndex(0);
    }
  }, [open]);

  if (!open) {
    return null;
  }

  const handleKeyDown = (evt: KeyboardEvent<HTMLInputElement>) => {
    if (evt.key === 'Escape') {
      evt.preventDefault();
      onClose();
      return;
    }

    if (evt.key === 'ArrowDown') {
      evt.preventDefault();
      setHighlightIndex((i) => (filtered.length === 0 ? 0 : (i + 1) % filtered.length));
      return;
    }

    if (evt.key === 'ArrowUp') {
      evt.preventDefault();
      setHighlightIndex((i) =>
        filtered.length === 0 ? 0 : (i - 1 + filtered.length) % filtered.length,
      );
      return;
    }

    if (evt.key === 'Enter') {
      evt.preventDefault();
      if (filtered.length === 1 && filtered[0]) {
        onSelect(filtered[0].id);
        onClose();
        return;
      }
      const target = filtered[highlightIndex];
      if (target) {
        onSelect(target.id);
        onClose();
      }
    }
  };

  return (
    <ModalSheet
      open={open}
      title={title}
      onClose={onClose}
      inline={inline}
      data-testid={dataTestId ?? 'searchable-picker'}
    >
      <div className="sen-input-group">
        <span
          style={{
            position: 'absolute',
            insetInlineStart: 10,
            color: 'var(--text-muted)',
            display: 'inline-flex',
            pointerEvents: 'none',
          }}
        >
          <SearchIcon size={14} />
        </span>
        <input
          type="search"
          autoFocus
          className="sen-input"
          style={{ paddingInlineStart: 32 }}
          aria-label={title}
          placeholder={effectivePlaceholder}
          value={query}
          onChange={(e) => {
            setQuery(e.target.value);
            setHighlightIndex(0);
          }}
          onKeyDown={handleKeyDown}
        />
      </div>

      <div className="sen-picker-list" role="listbox" aria-label={title}>
        {filtered.length === 0 ? (
          <div className="sen-selectmenu-empty">{tr.t('overlays.noMatchingOptions')}</div>
        ) : (
          filtered.map((item, idx) => {
            const isSelected = item.id === selectedId;
            const isHighlighted = idx === highlightIndex;
            return (
              <button
                key={item.id}
                type="button"
                role="option"
                aria-selected={isSelected}
                className={[
                  'sen-picker-item',
                  isSelected ? 'is-selected' : '',
                  isHighlighted ? 'is-highlighted' : '',
                ]
                  .filter(Boolean)
                  .join(' ')}
                onClick={() => {
                  onSelect(item.id);
                  onClose();
                }}
              >
                <span style={{ fontSize: 13, fontWeight: 600 }}>{item.label}</span>
                <span style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
                  {item.badge ? <Badge mono>{item.badge}</Badge> : null}
                  {isSelected ? <CheckIcon size={14} /> : null}
                </span>
              </button>
            );
          })
        )}
      </div>
    </ModalSheet>
  );
}

/* ============================================================================
 * ToastBanner — 4s base + 1s/20 chars (4–12s clamp) with hover pause
 * ============================================================================ */

export interface ToastBannerProps {
  readonly message: string | null;
  readonly tone?: 'info' | 'success' | 'warning' | 'error';
  readonly actionLabel?: string;
  readonly onAction?: () => void;
  readonly onDismiss: () => void;
}

function getToastDurationMs(text: string): number {
  const ms = 4000 + Math.floor(text.length / 20) * 1000;
  return Math.max(4000, Math.min(12000, ms));
}

export function ToastBanner({
  message,
  tone = 'info',
  actionLabel,
  onAction,
  onDismiss,
}: ToastBannerProps) {
  const tr = createTranslator(
    normalizeLocale(
      (typeof document !== 'undefined' ? document.documentElement.getAttribute('lang') : null) ||
        'en',
    ),
  );
  const [hovered, setHovered] = useState(false);

  useEffect(() => {
    if (!message || hovered) return undefined;
    const ms = getToastDurationMs(message);
    const timer = window.setTimeout(() => {
      onDismiss();
    }, ms);
    return () => {
      window.clearTimeout(timer);
    };
  }, [message, hovered, onDismiss]);

  if (!message) {
    return null;
  }

  const toneIcon =
    tone === 'success' ? (
      <CheckCircleIcon size={16} style={{ color: 'var(--accent-healthy)' }} />
    ) : tone === 'warning' || tone === 'error' ? (
      <WarningTriangleIcon
        size={16}
        style={{
          color: tone === 'error' ? 'var(--accent-destructive)' : 'var(--accent-warning)',
        }}
      />
    ) : (
      <InfoCircleIcon size={16} style={{ color: 'var(--accent-primary)' }} />
    );

  return (
    <div
      role="status"
      aria-live="polite"
      className="sen-toast"
      data-testid="toast-banner"
      onMouseEnter={() => {
        setHovered(true);
      }}
      onMouseLeave={() => {
        setHovered(false);
      }}
    >
      {toneIcon}
      <span style={{ flex: 1, minWidth: 0, overflowWrap: 'anywhere' }}>{message}</span>
      {actionLabel && onAction ? (
        <Button size="sm" variant="primary" onClick={onAction}>
          {actionLabel}
        </Button>
      ) : null}
      <button
        type="button"
        aria-label={tr.t('overlays.dismissNotification')}
        onClick={onDismiss}
        style={{
          border: 0,
          background: 'transparent',
          color: 'inherit',
          cursor: 'pointer',
          display: 'inline-flex',
          padding: 2,
        }}
      >
        <CloseXIcon size={14} />
      </button>
    </div>
  );
}
