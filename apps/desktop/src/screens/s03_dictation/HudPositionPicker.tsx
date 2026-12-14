import { useMemo } from 'react';
import { createTranslator, type TranslationKey } from '@dictator-liberated/i18n';
import type { HudSnapPosition } from '../../bridge';
import { Button, EyeIcon } from '../../components/ui';
import './hudPositionPicker.css';

const SNAP_ZONES: readonly {
  readonly id: HudSnapPosition;
  readonly labelKey: TranslationKey;
}[] = [
  { id: 'top-left', labelKey: 'hud.pos.topLeft' },
  { id: 'top-center', labelKey: 'hud.pos.topCenter' },
  { id: 'top-right', labelKey: 'hud.pos.topRight' },
  { id: 'center-left', labelKey: 'hud.pos.middleLeft' },
  { id: 'center', labelKey: 'hud.pos.center' },
  { id: 'center-right', labelKey: 'hud.pos.middleRight' },
  { id: 'bottom-left', labelKey: 'hud.pos.bottomLeft' },
  { id: 'bottom-center', labelKey: 'hud.pos.bottomCenter' },
  { id: 'bottom-right', labelKey: 'hud.pos.bottomRight' },
];

export interface HudPositionPickerProps {
  readonly value: HudSnapPosition;
  readonly locale?: string;
  readonly onChange: (zone: HudSnapPosition) => void;
  readonly onPreview?: () => void;
}

export function HudPositionPicker({
  value,
  locale = 'en',
  onChange,
  onPreview,
}: HudPositionPickerProps) {
  const tr = useMemo(() => createTranslator(locale), [locale]);
  const activeKey = SNAP_ZONES.find((z) => z.id === value)?.labelKey ?? 'hud.pos.bottomCenter';
  const activeLabel = tr.t(activeKey);

  return (
    <div className="sen-hud-picker" data-testid="hud-position-picker">
      <div className="sen-hud-picker-frame">
        <div className="sen-hud-picker-bezel">
          <div className="sen-hud-picker-surface">
            <div className="sen-hud-picker-topbar" aria-hidden="true">
              <span className="sen-hud-picker-topbar-dots">
                <span />
                <span />
                <span />
              </span>
              <span className="sen-hud-picker-topbar-bar" />
            </div>

            <div
              className="sen-hud-picker-zones"
              role="radiogroup"
              aria-label={tr.t('hud.pos.label')}
            >
              {SNAP_ZONES.map((zone) => {
                const isActive = value === zone.id;
                const zoneLabel = tr.t(zone.labelKey);
                return (
                  <button
                    key={zone.id}
                    type="button"
                    role="radio"
                    aria-checked={isActive}
                    aria-label={zoneLabel}
                    title={zoneLabel}
                    data-testid={`hud-snap-zone-${zone.id}`}
                    className={`sen-hud-picker-zone ${isActive ? 'is-active' : ''}`}
                    onClick={() => {
                      onChange(zone.id);
                    }}
                  >
                    <span className="sen-hud-picker-zone-dot" aria-hidden="true" />
                  </button>
                );
              })}
            </div>

            <div
              className="sen-hud-picker-pill"
              data-snap={value}
              data-testid="hud-picker-mini-pill"
              aria-hidden="true"
            >
              <span className="sen-hud-picker-live-dot" />
              <span className="sen-hud-picker-bars">
                <span className="sen-hud-picker-bar" />
                <span className="sen-hud-picker-bar" />
                <span className="sen-hud-picker-bar" />
                <span className="sen-hud-picker-bar" />
                <span className="sen-hud-picker-bar" />
              </span>
            </div>
          </div>
        </div>
        <div className="sen-hud-picker-stand-neck" aria-hidden="true" />
        <div className="sen-hud-picker-stand-base" aria-hidden="true" />
      </div>

      <div className="sen-hud-picker-footer">
        <span className="sen-hud-picker-status">
          <span>{tr.t('hud.pos.label')}:</span>
          <strong data-testid="hud-position-active-label">{activeLabel}</strong>
        </span>
        {onPreview ? (
          <Button
            size="sm"
            icon={<EyeIcon size={14} />}
            data-testid="dictation-preview-hud-btn"
            onClick={onPreview}
          >
            {tr.t('hud.pos.previewOnScreen')}
          </Button>
        ) : null}
      </div>
    </div>
  );
}
