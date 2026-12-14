import {
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ComponentPropsWithRef,
  type CSSProperties,
  type InputHTMLAttributes,
  type KeyboardEvent,
  type ReactNode,
  type RefObject,
} from 'react';
import { createTranslator, normalizeLocale } from '@dictator-liberated/i18n';
import { createPortal } from 'react-dom';
import { CheckIcon, ChevronDownIcon, EyeIcon, EyeOffIcon, MinusIcon, PlusIcon } from './Icons';
import './ui.css';

/* ============================================================================
 * Card, SectionHeader, SettingRow, Badge
 * ============================================================================ */

export interface CardProps {
  readonly children: ReactNode;
  readonly variant?: 'default' | 'subtle' | 'dashed' | 'alert' | 'danger';
  readonly interactive?: boolean;
  readonly className?: string;
  readonly id?: string;
  readonly 'data-layer'?: string;
  readonly 'data-testid'?: string;
}

export function Card({
  children,
  variant = 'default',
  interactive = false,
  className,
  id,
  'data-layer': dataLayer,
  'data-testid': dataTestId,
}: CardProps) {
  const variantClass = variant === 'default' ? '' : `sen-card--${variant}`;
  const interactiveClass = interactive ? 'sen-card--interactive' : '';
  return (
    <section
      id={id}
      className={['sen-card', variantClass, interactiveClass, className].filter(Boolean).join(' ')}
      data-layer={dataLayer}
      data-testid={dataTestId}
    >
      {children}
    </section>
  );
}

export interface SectionHeaderProps {
  readonly title: string;
  readonly subtitle?: string;
  readonly icon?: ReactNode;
  readonly actions?: ReactNode;
}

export function SectionHeader({ title, subtitle, icon, actions }: SectionHeaderProps) {
  return (
    <div className="sen-section-header">
      <div className="sen-section-heading">
        {icon ? <span className="sen-section-icon">{icon}</span> : null}
        <div className="sen-section-titles">
          <h3 className="sen-section-title">{title}</h3>
          {subtitle ? <p className="sen-section-subtitle">{subtitle}</p> : null}
        </div>
      </div>
      {actions ? <div className="sen-section-actions">{actions}</div> : null}
    </div>
  );
}

export interface SettingRowProps {
  readonly title: ReactNode;
  readonly description?: string;
  readonly icon?: ReactNode;
  readonly highlighted?: boolean;
  readonly actions?: ReactNode;
  readonly id?: string;
}

export function SettingRow({ title, description, icon, highlighted, actions, id }: SettingRowProps) {
  return (
    <div
      id={id}
      className={['sen-setting-row', highlighted ? 'is-highlighted' : ''].filter(Boolean).join(' ')}
    >
      <div className="sen-setting-row-main">
        {icon ? (
          <span className="sen-row-icon" aria-hidden="true">
            {icon}
          </span>
        ) : null}
        <div style={{ flex: '1 1 200px', minWidth: 0 }}>
          <div style={{ fontSize: 13, fontWeight: 600, overflowWrap: 'anywhere' }}>{title}</div>
          {description ? (
            <div style={{ fontSize: 12, color: 'var(--text-secondary)', marginTop: 2, overflowWrap: 'anywhere' }}>
              {description}
            </div>
          ) : null}
        </div>
      </div>
      {actions ? (
        <div
          style={{
            display: 'inline-flex',
            alignItems: 'center',
            gap: 8,
            flexWrap: 'wrap',
            maxWidth: '100%',
            minWidth: 0,
          }}
        >
          {actions}
        </div>
      ) : null}
    </div>
  );
}

export type BadgeTone = 'neutral' | 'primary' | 'healthy' | 'warning' | 'destructive';

export interface BadgeProps {
  readonly children: ReactNode;
  readonly tone?: BadgeTone;
  readonly mono?: boolean;
  readonly dot?: boolean;
  readonly className?: string;
  readonly 'data-testid'?: string;
}

export function Badge({
  children,
  tone = 'neutral',
  mono = false,
  dot = false,
  className,
  'data-testid': dataTestId,
}: BadgeProps) {
  const toneClass = tone === 'neutral' ? '' : `sen-badge--${tone}`;
  return (
    <span
      className={['sen-badge', toneClass, mono ? 'sen-badge--mono' : '', className]
        .filter(Boolean)
        .join(' ')}
      data-testid={dataTestId}
    >
      {dot ? <span className="sen-badge-dot" aria-hidden="true" /> : null}
      {children}
    </span>
  );
}

/* ============================================================================
 * Button & Switch
 * ============================================================================ */

export interface ButtonProps extends ComponentPropsWithRef<'button'> {
  readonly variant?: 'secondary' | 'primary' | 'destructive' | 'ghost';
  readonly size?: 'sm' | 'md' | 'lg';
  readonly icon?: ReactNode;
}

export function Button({
  variant = 'secondary',
  size = 'md',
  icon,
  children,
  className,
  type = 'button',
  ...rest
}: ButtonProps) {
  const variantClass = variant === 'secondary' ? '' : `sen-btn--${variant}`;
  const sizeClass = size === 'md' ? '' : `sen-btn--${size}`;
  return (
    <button
      type={type}
      className={['sen-btn', variantClass, sizeClass, className].filter(Boolean).join(' ')}
      {...rest}
    >
      {icon}
      {children}
    </button>
  );
}

export interface SwitchProps {
  readonly checked: boolean;
  readonly onChange: (checked: boolean) => void;
  readonly label: string;
  readonly disabled?: boolean;
  readonly 'data-testid'?: string;
}

export function Switch({
  checked,
  onChange,
  label,
  disabled = false,
  'data-testid': dataTestId,
}: SwitchProps) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      className={['sen-switch', checked ? 'is-checked' : ''].filter(Boolean).join(' ')}
      data-testid={dataTestId}
      onClick={() => {
        if (!disabled) {
          onChange(!checked);
        }
      }}
    >
      <span className="sen-switch-thumb" aria-hidden="true" />
    </button>
  );
}

/* ============================================================================
 * SegmentedControl
 * ============================================================================ */

export interface SegmentedOption<T extends string> {
  readonly value: T;
  readonly label: string;
  readonly icon?: ReactNode;
  readonly disabled?: boolean;
}

export interface SegmentedControlProps<T extends string> {
  readonly options: readonly SegmentedOption<T>[];
  readonly value: T;
  readonly onChange: (value: T) => void;
  readonly ariaLabel: string;
  readonly 'data-testid'?: string;
}

export function SegmentedControl<T extends string>({
  options,
  value,
  onChange,
  ariaLabel,
  'data-testid': dataTestId,
}: SegmentedControlProps<T>) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const btnRefs = useRef<Record<string, HTMLButtonElement | null>>({});
  const [thumb, setThumb] = useState<{
    readonly left: number;
    readonly top: number;
    readonly width: number;
    readonly height: number;
  } | null>(null);

  useLayoutEffect(() => {
    const measure = () => {
      const btn = btnRefs.current[value];
      if (!btn || btn.offsetWidth <= 0 || btn.offsetHeight <= 0) {
        setThumb((prev) => (prev === null ? prev : null));
        return;
      }
      const nextLeft = btn.offsetLeft;
      const nextTop = btn.offsetTop;
      const nextWidth = btn.offsetWidth;
      const nextHeight = btn.offsetHeight;
      setThumb((prev) => {
        if (
          prev &&
          prev.left === nextLeft &&
          prev.top === nextTop &&
          prev.width === nextWidth &&
          prev.height === nextHeight
        ) {
          return prev;
        }
        return { left: nextLeft, top: nextTop, width: nextWidth, height: nextHeight };
      });
    };

    measure();
    if (typeof window === 'undefined') return undefined;

    let ro: ResizeObserver | null = null;
    if (typeof ResizeObserver !== 'undefined' && containerRef.current) {
      ro = new ResizeObserver(measure);
      ro.observe(containerRef.current);
    }
    window.addEventListener('resize', measure);
    return () => {
      ro?.disconnect();
      window.removeEventListener('resize', measure);
    };
  }, [value, options]);

  return (
    <div
      ref={containerRef}
      className={['sen-segmented', thumb ? 'has-thumb' : ''].filter(Boolean).join(' ')}
      role="group"
      aria-label={ariaLabel}
      data-testid={dataTestId}
    >
      {thumb ? (
        <span
          className="sen-segmented-thumb"
          aria-hidden="true"
          style={{
            width: `${thumb.width}px`,
            height: `${thumb.height}px`,
            transform: `translate3d(${thumb.left}px, ${thumb.top}px, 0)`,
          }}
        />
      ) : null}
      {options.map((opt) => {
        const selected = opt.value === value;
        return (
          <button
            key={opt.value}
            ref={(el) => {
              btnRefs.current[opt.value] = el;
            }}
            type="button"
            disabled={opt.disabled}
            aria-pressed={selected}
            className={['sen-segmented-btn', selected ? 'is-selected' : '']
              .filter(Boolean)
              .join(' ')}
            onClick={() => {
              onChange(opt.value);
            }}
          >
            {opt.icon}
            <span>{opt.label}</span>
          </button>
        );
      })}
    </div>
  );
}

/* ============================================================================
 * SelectMenu — Custom ARIA Combobox + Listbox (NEVER raw <select>)
 * ============================================================================ */

export interface AnchoredMenuPortalProps {
  readonly open: boolean;
  readonly anchorRef: RefObject<HTMLElement | null>;
  readonly onClose: () => void;
  readonly align?: 'start' | 'end' | 'stretch';
  readonly minWidth?: number;
  readonly maxWidth?: number;
  readonly offset?: number;
  readonly zIndex?: number;
  readonly className?: string;
  readonly role?: string;
  readonly 'aria-label'?: string;
  readonly 'data-testid'?: string;
  readonly onKeyDown?: (evt: KeyboardEvent<HTMLElement>) => void;
  readonly children: ReactNode;
}

export function AnchoredMenuPortal({
  open,
  anchorRef,
  onClose,
  align = 'start',
  minWidth,
  maxWidth = 360,
  offset = 6,
  zIndex = 1200,
  className = '',
  role,
  'aria-label': ariaLabel,
  'data-testid': dataTestId,
  onKeyDown,
  children,
}: AnchoredMenuPortalProps) {
  const panelRef = useRef<HTMLDivElement | null>(null);
  const [coords, setCoords] = useState<{
    left: number;
    top: number;
    width?: number;
    placement: 'bottom' | 'top';
  }>({ left: 8, top: 8, placement: 'bottom' });

  useLayoutEffect(() => {
    if (!open || typeof window === 'undefined') return undefined;

    let pendingRaf = 0;

    const updatePosition = () => {
      pendingRaf = 0;
      const anchor = anchorRef.current;
      const panel = panelRef.current;
      if (!anchor) return;
      const anchorRect = anchor.getBoundingClientRect();
      const panelRect = panel?.getBoundingClientRect();
      const margin = 8;
      const vw = window.innerWidth || 1280;
      const vh = window.innerHeight || 800;
      const isRtl =
        typeof document !== 'undefined' &&
        (anchor.closest('[dir]')?.getAttribute('dir') ??
          document.documentElement.getAttribute('dir')) === 'rtl';

      const desiredWidth =
        align === 'stretch'
          ? Math.max(minWidth ?? 0, anchorRect.width)
          : Math.max(minWidth ?? 0, panelRect?.width ?? 0);
      const effectiveWidth = Math.min(maxWidth, Math.max(desiredWidth, 160));
      const panelHeight = panelRect?.height || 220;

      const alignRightEdge =
        (align === 'end' && !isRtl) || (align === 'start' && isRtl);
      let left = alignRightEdge
        ? anchorRect.right - effectiveWidth
        : anchorRect.left;
      left = Math.max(margin, Math.min(left, vw - effectiveWidth - margin));

      let top = anchorRect.bottom + offset;
      let placement: 'bottom' | 'top' = 'bottom';
      if (top + panelHeight > vh - margin && anchorRect.top - offset - panelHeight >= margin) {
        top = anchorRect.top - offset - panelHeight;
        placement = 'top';
      } else {
        top = Math.max(margin, Math.min(top, vh - panelHeight - margin));
      }

      const nextLeft = Math.round(left);
      const nextTop = Math.round(top);
      const nextWidth =
        align === 'stretch' ? Math.round(Math.max(minWidth ?? 0, anchorRect.width)) : undefined;

      setCoords((prev) => {
        if (
          prev.left === nextLeft &&
          prev.top === nextTop &&
          prev.width === nextWidth &&
          prev.placement === placement
        ) {
          return prev;
        }
        return {
          left: nextLeft,
          top: nextTop,
          width: nextWidth,
          placement,
        };
      });
    };

    const scheduleUpdate = () => {
      if (pendingRaf !== 0) return;
      pendingRaf = window.requestAnimationFrame(updatePosition);
    };

    updatePosition();
    const mountRaf = window.requestAnimationFrame(updatePosition);
    window.addEventListener('resize', scheduleUpdate, { passive: true });
    window.addEventListener('scroll', scheduleUpdate, { capture: true, passive: true });
    return () => {
      window.cancelAnimationFrame(mountRaf);
      if (pendingRaf !== 0) {
        window.cancelAnimationFrame(pendingRaf);
      }
      window.removeEventListener('resize', scheduleUpdate);
      window.removeEventListener('scroll', scheduleUpdate, true);
    };
  }, [open, anchorRef, align, minWidth, maxWidth, offset]);

  useEffect(() => {
    if (!open || typeof window === 'undefined') return undefined;

    const handlePointerDown = (evt: MouseEvent) => {
      const target = evt.target as Node | null;
      if (!target) return;
      if (panelRef.current?.contains(target) || anchorRef.current?.contains(target)) {
        return;
      }
      onClose();
    };

    const handleWindowKeyDown = (evt: globalThis.KeyboardEvent) => {
      if (evt.key === 'Escape') {
        evt.stopPropagation();
        onClose();
      }
    };

    const handleBlur = () => {
      onClose();
    };

    window.addEventListener('mousedown', handlePointerDown);
    window.addEventListener('keydown', handleWindowKeyDown);
    window.addEventListener('blur', handleBlur);
    return () => {
      window.removeEventListener('mousedown', handlePointerDown);
      window.removeEventListener('keydown', handleWindowKeyDown);
      window.removeEventListener('blur', handleBlur);
    };
  }, [open, anchorRef, onClose]);

  if (!open || typeof document === 'undefined') {
    return null;
  }

  const style: CSSProperties = {
    position: 'fixed',
    left: `${coords.left}px`,
    top: `${coords.top}px`,
    minWidth: minWidth ? `${minWidth}px` : undefined,
    maxWidth: `${maxWidth}px`,
    width: coords.width ? `${coords.width}px` : undefined,
    zIndex,
  };

  return createPortal(
    <div
      ref={panelRef}
      role={role}
      aria-label={ariaLabel}
      data-testid={dataTestId}
      data-placement={coords.placement}
      data-align={align}
      className={['sen-portal-menu', className].filter(Boolean).join(' ')}
      style={style}
      onKeyDown={onKeyDown}
    >
      {children}
    </div>,
    document.body,
  );
}

export interface SelectMenuOption<T extends string = string> {
  readonly value: T;
  readonly label: string;
  readonly detail?: string;
  readonly disabled?: boolean;
}

export interface SelectMenuProps<T extends string = string> {
  readonly options: readonly SelectMenuOption<T>[];
  readonly value: T;
  readonly onChange: (value: T) => void;
  readonly ariaLabel: string;
  readonly placeholder?: string;
  readonly searchable?: boolean;
  readonly disabled?: boolean;
  readonly 'data-testid'?: string;
}

export function SelectMenu<T extends string = string>({
  options,
  value,
  onChange,
  ariaLabel,
  placeholder = 'Select…',
  searchable = false,
  disabled = false,
  'data-testid': dataTestId,
}: SelectMenuProps<T>) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState('');
  const [activeIndex, setActiveIndex] = useState(0);
  const rootRef = useRef<HTMLDivElement | null>(null);
  const triggerRef = useRef<HTMLButtonElement | null>(null);
  const listboxId = useId();

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return options;
    return options.filter(
      (opt) =>
        opt.label.toLowerCase().includes(q) ||
        (opt.detail?.toLowerCase().includes(q) ?? false) ||
        opt.value.toLowerCase().includes(q),
    );
  }, [options, query]);

  const selectedOption = options.find((o) => o.value === value);

  const closeMenu = () => {
    setOpen(false);
    setQuery('');
  };

  const openMenu = () => {
    if (disabled) return;
    const idx = Math.max(
      0,
      options.findIndex((o) => o.value === value),
    );
    setActiveIndex(idx);
    setOpen(true);
  };

  const commitOption = (opt: SelectMenuOption<T>) => {
    if (opt.disabled) return;
    onChange(opt.value);
    setOpen(false);
    setQuery('');
    triggerRef.current?.focus();
  };

  const handleKeyDown = (evt: KeyboardEvent<HTMLElement>) => {
    if (disabled) return;

    if (!open) {
      if (evt.key === 'ArrowDown' || evt.key === 'ArrowUp' || evt.key === 'Enter' || evt.key === ' ') {
        evt.preventDefault();
        openMenu();
      }
      return;
    }

    if (evt.key === 'Escape') {
      evt.preventDefault();
      setOpen(false);
      setQuery('');
      triggerRef.current?.focus();
      return;
    }

    if (evt.key === 'ArrowDown') {
      evt.preventDefault();
      setActiveIndex((prev) => (filtered.length === 0 ? 0 : (prev + 1) % filtered.length));
      return;
    }

    if (evt.key === 'ArrowUp') {
      evt.preventDefault();
      setActiveIndex((prev) =>
        filtered.length === 0 ? 0 : (prev - 1 + filtered.length) % filtered.length,
      );
      return;
    }

    if (evt.key === 'Home') {
      evt.preventDefault();
      setActiveIndex(0);
      return;
    }

    if (evt.key === 'End') {
      evt.preventDefault();
      setActiveIndex(Math.max(0, filtered.length - 1));
      return;
    }

    if (evt.key === 'Enter') {
      evt.preventDefault();
      const target = filtered[activeIndex];
      if (target) {
        commitOption(target);
      }
    }
  };

  const activeOption = filtered[activeIndex];

  const tr = createTranslator(
    normalizeLocale(
      (typeof document !== 'undefined' ? document.documentElement.getAttribute('lang') : null) ||
        'en',
    ),
  );

  return (
    <div ref={rootRef} className="sen-selectmenu" data-testid={dataTestId}>
      <button
        ref={triggerRef}
        type="button"
        role="combobox"
        aria-label={ariaLabel}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={listboxId}
        aria-activedescendant={open && activeOption ? `${listboxId}-${activeOption.value}` : undefined}
        disabled={disabled}
        className="sen-selectmenu-trigger"
        onClick={() => {
          if (open) {
            setOpen(false);
            setQuery('');
          } else {
            openMenu();
          }
        }}
        onKeyDown={handleKeyDown}
      >
        <span className="sen-selectmenu-value">
          {selectedOption?.label ? selectedOption.label : placeholder}
        </span>
        <span className="sen-selectmenu-chevron">
          <ChevronDownIcon size={14} />
        </span>
      </button>

      <AnchoredMenuPortal
        open={open}
        anchorRef={triggerRef}
        onClose={closeMenu}
        align="stretch"
        minWidth={200}
        className="sen-selectmenu-popover sen-selectmenu-popover--portal"
        onKeyDown={handleKeyDown}
      >
        {searchable ? (
          <input
            type="search"
            className="sen-selectmenu-search"
            placeholder={tr.t('overlays.filterOptionsPlaceholder')}
            aria-label={ariaLabel}
            value={query}
            autoFocus
            onChange={(e) => {
              setQuery(e.target.value);
              setActiveIndex(0);
            }}
          />
        ) : null}

        <ul id={listboxId} role="listbox" aria-label={ariaLabel} className="sen-selectmenu-listbox">
          {filtered.length === 0 ? (
            <li className="sen-selectmenu-empty">{tr.t('overlays.noMatchingOptions')}</li>
          ) : (
            filtered.map((opt, idx) => {
              const isSelected = opt.value === value;
              const isActive = idx === activeIndex;
              return (
                <li
                  key={opt.value}
                  id={`${listboxId}-${opt.value}`}
                  role="option"
                  aria-selected={isSelected}
                  aria-disabled={opt.disabled}
                  className={[
                    'sen-selectmenu-option',
                    isSelected ? 'is-selected' : '',
                    isActive ? 'is-active' : '',
                  ]
                    .filter(Boolean)
                    .join(' ')}
                  onMouseEnter={() => {
                    setActiveIndex(idx);
                  }}
                  onClick={() => {
                    commitOption(opt);
                  }}
                >
                  <div className="sen-selectmenu-option-text">
                    <span className="sen-selectmenu-option-label">{opt.label}</span>
                    {opt.detail ? (
                      <span className="sen-selectmenu-option-detail">{opt.detail}</span>
                    ) : null}
                  </div>
                  {isSelected ? <CheckIcon size={14} /> : null}
                </li>
              );
            })
          )}
        </ul>
      </AnchoredMenuPortal>
    </div>
  );
}

/* ============================================================================
 * Stepper, Slider, Keycap, Meter, Tabs
 * ============================================================================ */

export interface StepperProps {
  readonly value: number;
  readonly min: number;
  readonly max: number;
  readonly step?: number;
  readonly unit?: string;
  readonly onChange: (next: number) => void;
  readonly ariaLabel: string;
  readonly disabled?: boolean;
  readonly 'data-testid'?: string;
}

export function Stepper({
  value,
  min,
  max,
  step = 1,
  unit,
  onChange,
  ariaLabel,
  disabled = false,
  'data-testid': dataTestId,
}: StepperProps) {
  const canDec = !disabled && value - step >= min;
  const canInc = !disabled && value + step <= max;

  return (
    <div className="sen-stepper" role="group" aria-label={ariaLabel} data-testid={dataTestId}>
      <button
        type="button"
        className="sen-stepper-btn"
        aria-label={`Decrease ${ariaLabel}`}
        disabled={!canDec}
        onClick={() => {
          onChange(Math.max(min, value - step));
        }}
      >
        <MinusIcon size={13} />
      </button>
      <span className="sen-stepper-val">
        {value}
        {unit ? ` ${unit}` : ''}
      </span>
      <button
        type="button"
        className="sen-stepper-btn"
        aria-label={`Increase ${ariaLabel}`}
        disabled={!canInc}
        onClick={() => {
          onChange(Math.min(max, value + step));
        }}
      >
        <PlusIcon size={13} />
      </button>
    </div>
  );
}

export interface SliderProps {
  readonly value: number;
  readonly min: number;
  readonly max: number;
  readonly step?: number;
  readonly unit?: string;
  readonly onChange: (next: number) => void;
  readonly ariaLabel: string;
  readonly disabled?: boolean;
}

export function Slider({
  value,
  min,
  max,
  step = 1,
  unit = '%',
  onChange,
  ariaLabel,
  disabled = false,
}: SliderProps) {
  return (
    <div className="sen-slider-wrap">
      <input
        type="range"
        className="sen-slider"
        min={min}
        max={max}
        step={step}
        value={value}
        disabled={disabled}
        aria-label={ariaLabel}
        onChange={(e) => {
          onChange(Number(e.target.value));
        }}
      />
      <span className="sen-slider-readout">
        {value}
        {unit}
      </span>
    </div>
  );
}

export interface KeycapProps {
  readonly children: ReactNode;
  readonly className?: string;
}

export function Keycap({ children, className }: KeycapProps) {
  return (
    <bdi dir="ltr">
      <kbd className={['sen-keycap', className].filter(Boolean).join(' ')}>{children}</kbd>
    </bdi>
  );
}

export interface MeterProps {
  readonly value: number;
  readonly max?: number;
  readonly label?: string;
  readonly detail?: string;
  readonly tone?: 'primary' | 'healthy' | 'warning' | 'destructive';
}

export function Meter({
  value,
  max = 100,
  label,
  detail,
  tone = 'primary',
}: MeterProps) {
  const ratio = max <= 0 ? 0 : Math.max(0, Math.min(1, value / max));
  const toneClass = tone === 'primary' ? '' : `sen-meter-fill--${tone}`;

  return (
    <div className="sen-meter">
      {label || detail ? (
        <div className="sen-meter-head">
          {label ? <span style={{ fontWeight: 600 }}>{label}</span> : <span />}
          {detail ? <span className="sen-badge--mono">{detail}</span> : null}
        </div>
      ) : null}
      <div
        className="sen-meter-track"
        role="progressbar"
        aria-label={label ?? 'Progress'}
        aria-valuemin={0}
        aria-valuemax={max}
        aria-valuenow={Math.round(ratio * max)}
      >
        <div
          className={['sen-meter-fill', toneClass].filter(Boolean).join(' ')}
          style={{ transform: `scaleX(${ratio})` }}
        />
      </div>
    </div>
  );
}

export interface TabItem<T extends string = string> {
  readonly id: T;
  readonly label: string;
  readonly icon?: ReactNode;
  readonly badge?: string | number;
}

export interface TabsProps<T extends string = string> {
  readonly items: readonly TabItem<T>[];
  readonly value: T;
  readonly onChange: (id: T) => void;
  readonly ariaLabel: string;
}

export function Tabs<T extends string = string>({
  items,
  value,
  onChange,
  ariaLabel,
}: TabsProps<T>) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const tabRefs = useRef<Record<string, HTMLButtonElement | null>>({});
  const [thumb, setThumb] = useState<{
    readonly left: number;
    readonly top: number;
    readonly width: number;
    readonly height: number;
  } | null>(null);

  useLayoutEffect(() => {
    const measure = () => {
      const btn = tabRefs.current[value];
      if (!btn || btn.offsetWidth <= 0 || btn.offsetHeight <= 0) {
        setThumb((prev) => (prev === null ? prev : null));
        return;
      }
      const nextLeft = btn.offsetLeft;
      const nextTop = btn.offsetTop;
      const nextWidth = btn.offsetWidth;
      const nextHeight = btn.offsetHeight;
      setThumb((prev) => {
        if (
          prev &&
          prev.left === nextLeft &&
          prev.top === nextTop &&
          prev.width === nextWidth &&
          prev.height === nextHeight
        ) {
          return prev;
        }
        return { left: nextLeft, top: nextTop, width: nextWidth, height: nextHeight };
      });
    };

    measure();
    if (typeof window === 'undefined') return undefined;

    let ro: ResizeObserver | null = null;
    if (typeof ResizeObserver !== 'undefined' && containerRef.current) {
      ro = new ResizeObserver(measure);
      ro.observe(containerRef.current);
    }
    window.addEventListener('resize', measure);
    return () => {
      ro?.disconnect();
      window.removeEventListener('resize', measure);
    };
  }, [value, items]);

  return (
    <div
      ref={containerRef}
      className={['sen-tabs', thumb ? 'has-thumb' : ''].filter(Boolean).join(' ')}
      role="tablist"
      aria-label={ariaLabel}
    >
      {thumb ? (
        <span
          className="sen-tabs-thumb"
          aria-hidden="true"
          style={{
            width: `${thumb.width}px`,
            height: `${thumb.height}px`,
            transform: `translate3d(${thumb.left}px, ${thumb.top}px, 0)`,
          }}
        />
      ) : null}
      {items.map((item) => {
        const active = item.id === value;
        return (
          <button
            key={item.id}
            ref={(el) => {
              tabRefs.current[item.id] = el;
            }}
            type="button"
            role="tab"
            aria-selected={active}
            className={['sen-tab-btn', active ? 'is-active' : ''].filter(Boolean).join(' ')}
            onClick={() => {
              onChange(item.id);
            }}
          >
            {item.icon}
            <span>{item.label}</span>
            {item.badge !== undefined ? <Badge>{item.badge}</Badge> : null}
          </button>
        );
      })}
    </div>
  );
}

/* ============================================================================
 * TextInput & SecretInput
 * ============================================================================ */

export interface TextInputProps extends Omit<InputHTMLAttributes<HTMLInputElement>, 'onChange'> {
  readonly value: string;
  readonly onChange: (value: string) => void;
  readonly mono?: boolean;
  readonly ariaLabel: string;
}

export function TextInput({
  value,
  onChange,
  mono = false,
  ariaLabel,
  className,
  ...rest
}: TextInputProps) {
  return (
    <input
      className={['sen-input', mono ? 'sen-input--mono' : '', className].filter(Boolean).join(' ')}
      value={value}
      aria-label={ariaLabel}
      onChange={(e) => {
        onChange(e.target.value);
      }}
      {...rest}
    />
  );
}

export interface SecretInputProps {
  readonly value: string;
  readonly onChange: (value: string) => void;
  readonly placeholder?: string;
  readonly ariaLabel: string;
  readonly disabled?: boolean;
  readonly 'data-testid'?: string;
}

export function SecretInput({
  value,
  onChange,
  placeholder,
  ariaLabel,
  disabled = false,
  'data-testid': dataTestId,
}: SecretInputProps) {
  const [revealed, setRevealed] = useState(false);

  return (
    <div className="sen-input-group">
      <input
        type={revealed ? 'text' : 'password'}
        dir="ltr"
        autoComplete="off"
        spellCheck={false}
        disabled={disabled}
        className="sen-input sen-input--mono sen-input--with-action"
        value={value}
        placeholder={placeholder}
        aria-label={ariaLabel}
        data-testid={dataTestId}
        onChange={(e) => {
          onChange(e.target.value);
        }}
      />
      <button
        type="button"
        className="sen-input-adornment"
        disabled={disabled}
        aria-label={revealed ? 'Hide secret' : 'Reveal secret'}
        aria-pressed={revealed}
        onClick={() => {
          setRevealed((r) => !r);
        }}
      >
        {revealed ? <EyeOffIcon size={15} /> : <EyeIcon size={15} />}
      </button>
    </div>
  );
}
