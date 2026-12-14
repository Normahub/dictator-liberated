import { useEffect, useMemo, useState } from 'react';
import { createTranslator, type Translator } from '@dictator-liberated/i18n';
import { CheckIcon, CloseXIcon, KeyboardIcon } from '../ui';
import type {
  ModifierSide,
  ShortcutBinding,
  ShortcutMode,
  ShortcutRecorderProps,
} from './types';

function getModes(tr: Translator): readonly {
  readonly id: ShortcutMode;
  readonly label: string;
  readonly hint: string;
}[] {
  const isRu = tr.locale === 'ru';
  return [
    {
      id: 'HoldOrDoubleTap',
      label: tr.t('dictation.mode.holdOrDoubleTap'),
      hint: isRu
        ? 'Удерживайте ≥300 мс для диктовки или нажмите дважды для режима без удержания.'
        : 'Hold ≥300ms to speak, or double-tap to lock hands-free.',
    },
    {
      id: 'Hold',
      label: tr.t('dictation.mode.hold'),
      hint: isRu
        ? 'Удерживайте клавишу во время речи; отпустите для распознавания.'
        : 'Press and hold while speaking; release to transcribe.',
    },
    {
      id: 'Tap',
      label: tr.t('dictation.mode.tap'),
      hint: isRu
        ? 'Нажмите один раз, чтобы начать запись без удержания; нажмите снова, чтобы завершить.'
        : 'Tap once to start hands-free recording; tap again to finish.',
    },
    {
      id: 'DoubleTap',
      label: tr.t('dictation.mode.doubleTap'),
      hint: tr.t('dictation.mode.doubleTapNoticeDesc'),
    },
  ];
}

function getSideLabel(side: ModifierSide, tr: Translator): string {
  switch (side) {
    case 'Left':
      return tr.t('dictation.shortcut.left');
    case 'Either':
      return tr.t('dictation.shortcut.either');
    case 'Right':
      return tr.t('dictation.shortcut.right');
  }
}

const SIDES: readonly ModifierSide[] = ['Left', 'Either', 'Right'];

const MODIFIER_KEYS = new Set(['Alt', 'Control', 'Shift', 'Meta', 'OS', 'AltGraph']);
const FUNCTION_KEY_REGEX = /^F([1-9]|1[0-9]|20)$/;
const STANDALONE_SPECIAL_KEYS = new Set([
  'Insert',
  'Pause',
  'ScrollLock',
  'PrintScreen',
  'Home',
  'End',
  'PageUp',
  'PageDown',
]);
const RESERVED_COMBOS = new Set(['Alt+Tab', 'Meta+L', 'Control+Alt+Delete', 'Alt+F4']);

const MODIFIER_ORDER = ['Ctrl', 'Alt', 'Shift', 'Super', 'Fn'] as const;
const CODE_LETTER_REGEX = /^Key([A-Z])$/;
const CODE_DIGIT_REGEX = /^Digit([0-9])$/;

function normalizeKeyLabel(key: string): string {
  if (key === ' ') return 'Space';
  if (key === 'Control') return 'Ctrl';
  if (key === 'Meta' || key === 'OS') return 'Super';
  if (key === 'Escape') return 'Escape';
  if (key.length === 1) return key.toUpperCase();
  return key;
}

function normalizeEventKey(event: KeyboardEvent): string {
  const code = typeof event.code === 'string' ? event.code : '';
  if (code) {
    const letterMatch = CODE_LETTER_REGEX.exec(code);
    if (letterMatch?.[1]) return letterMatch[1];
    const digitMatch = CODE_DIGIT_REGEX.exec(code);
    if (digitMatch?.[1]) return digitMatch[1];
    if (code === 'Space') return 'Space';
    if (FUNCTION_KEY_REGEX.test(code)) return code;
  }
  return normalizeKeyLabel(event.key);
}

function orderModifiers(mods: Iterable<string>): string[] {
  const set = new Set(mods);
  return MODIFIER_ORDER.filter((m) => set.has(m));
}

function normalizeModifierToken(token: string): string | null {
  switch (token.trim().toLowerCase()) {
    case 'ctrl':
    case 'control':
      return 'Ctrl';
    case 'alt':
    case 'option':
      return 'Alt';
    case 'shift':
      return 'Shift';
    case 'super':
    case 'meta':
    case 'cmd':
    case 'command':
    case 'win':
      return 'Super';
    case 'fn':
      return 'Fn';
    default:
      return null;
  }
}

function formatBindingTokens(binding: ShortcutBinding): string[] {
  if (binding.isModifierOnly) {
    const sidePrefix = binding.side === 'Either' ? '' : `${binding.side} `;
    return [`${sidePrefix}${binding.key}`];
  }
  const modSet = new Set<string>();
  for (const mod of binding.modifiers) {
    const norm = normalizeModifierToken(mod);
    if (norm) modSet.add(norm);
  }
  let baseKey = '';
  for (const part of binding.key.split('+')) {
    const trimmed = part.trim();
    if (!trimmed) continue;
    const norm = normalizeModifierToken(trimmed);
    if (norm) {
      modSet.add(norm);
    } else {
      baseKey = trimmed;
    }
  }
  const orderedMods = orderModifiers(modSet);
  const finalKey = baseKey || binding.key.trim();
  return finalKey ? [...orderedMods, finalKey] : orderedMods;
}

export function ShortcutRecorder({
  value,
  mode,
  cancelKey = 'Escape',
  onChange,
  onModeChange,
  onCancelKeyChange,
  showCancelKey = true,
  compact = false,
  locale = 'en',
}: ShortcutRecorderProps & { readonly locale?: string }) {
  const tr = useMemo(() => createTranslator(locale), [locale]);
  const isRu = tr.locale === 'ru';
  const modes = useMemo(() => getModes(tr), [tr]);
  const [recordingTarget, setRecordingTarget] = useState<'primary' | 'cancel' | null>(null);
  const [liveMods, setLiveMods] = useState<string[]>([]);
  const [warning, setWarning] = useState<string | null>(null);
  const [justSaved, setJustSaved] = useState(false);

  useEffect(() => {
    if (!justSaved) {
      return undefined;
    }
    const timer = window.setTimeout(() => {
      setJustSaved(false);
    }, 1000);
    return () => {
      window.clearTimeout(timer);
    };
  }, [justSaved]);

  useEffect(() => {
    if (!recordingTarget) {
      setLiveMods([]);
      return undefined;
    }

    const heldMods = new Map<string, ModifierSide>();
    let peakModCount = 0;
    let hadNonModKey = false;

    const handleKeyDown = (event: KeyboardEvent) => {
      event.preventDefault();
      event.stopPropagation();

      if (recordingTarget === 'primary' && event.key === 'Escape') {
        heldMods.clear();
        setLiveMods([]);
        setRecordingTarget(null);
        setWarning(null);
        return;
      }

      if (recordingTarget === 'cancel') {
        const normalized = normalizeEventKey(event);
        if (!MODIFIER_KEYS.has(event.key)) {
          onCancelKeyChange?.(normalized);
          setRecordingTarget(null);
          setJustSaved(true);
          setWarning(null);
        }
        return;
      }

      if (MODIFIER_KEYS.has(event.key)) {
        const side: ModifierSide =
          event.location === 1 ? 'Left' : event.location === 2 ? 'Right' : 'Either';
        const modName = normalizeKeyLabel(event.key);
        heldMods.set(modName, side);
        peakModCount = Math.max(peakModCount, heldMods.size);
        setLiveMods(orderModifiers(heldMods.keys()));
        setWarning(null);
        return;
      }

      const modSet = new Set<string>(heldMods.keys());
      if (event.ctrlKey) modSet.add('Ctrl');
      if (event.altKey) modSet.add('Alt');
      if (event.shiftKey) modSet.add('Shift');
      if (event.metaKey) modSet.add('Super');
      const activeMods = orderModifiers(modSet);

      const keyLabel = normalizeEventKey(event);
      const isStandaloneAllowed =
        FUNCTION_KEY_REGEX.test(keyLabel) || STANDALONE_SPECIAL_KEYS.has(keyLabel);

      if (activeMods.length === 0 && !isStandaloneAllowed) {
        setWarning(
          isRu
            ? 'Сочетайте с модификатором (Ctrl, Alt, Shift, Super) или используйте F1–F20.'
            : 'Combine with a modifier (Ctrl, Alt, Shift, Super) or use F1–F20.',
        );
        return;
      }

      const comboString = [...activeMods, keyLabel].join('+');
      if (RESERVED_COMBOS.has(comboString)) {
        setWarning(
          isRu
            ? `«${comboString}» может конфликтовать с системным сочетанием клавиш.`
            : `"${comboString}" may conflict with an OS shortcut.`,
        );
      } else {
        setWarning(null);
      }

      hadNonModKey = true;
      heldMods.clear();
      setLiveMods([]);
      onChange({
        key: keyLabel,
        modifiers: activeMods,
        side: 'Either',
        isModifierOnly: false,
      });
      setRecordingTarget(null);
      setJustSaved(true);
    };

    const handleKeyUp = (event: KeyboardEvent) => {
      if (recordingTarget !== 'primary' || !MODIFIER_KEYS.has(event.key)) {
        return;
      }
      event.preventDefault();
      event.stopPropagation();

      const modName = normalizeKeyLabel(event.key);
      const side: ModifierSide =
        heldMods.get(modName) ??
        (event.location === 1 ? 'Left' : event.location === 2 ? 'Right' : 'Either');
      heldMods.delete(modName);
      setLiveMods(orderModifiers(heldMods.keys()));

      if (!hadNonModKey && peakModCount === 1 && heldMods.size === 0) {
        onChange({
          key: modName,
          modifiers: [],
          side,
          isModifierOnly: true,
        });
        setRecordingTarget(null);
        setJustSaved(true);
        setWarning(null);
      } else if (heldMods.size === 0) {
        peakModCount = 0;
        hadNonModKey = false;
      }
    };

    window.addEventListener('keydown', handleKeyDown, true);
    window.addEventListener('keyup', handleKeyUp, true);
    return () => {
      window.removeEventListener('keydown', handleKeyDown, true);
      window.removeEventListener('keyup', handleKeyUp, true);
    };
  }, [recordingTarget, onChange, onCancelKeyChange, isRu]);

  const tokens =
    recordingTarget === 'primary' && liveMods.length > 0
      ? [...liveMods, '…']
      : formatBindingTokens(value);
  const activeModeMeta = modes.find((item) => item.id === mode) ?? modes[0]!;
  const doubleTapFallbackWarning =
    mode === 'DoubleTap' && value.isModifierOnly
      ? tr.t('dictation.mode.doubleTapNoticeDesc')
      : null;

  return (
    <div
      className={`sen-shortcut-recorder ${compact ? 'is-compact' : ''}`}
      data-layer="ShortcutRecorder"
      data-testid="shortcut-recorder"
    >
      <div className="sen-sr-row">
        <div className="sen-sr-label-col">
          <span className="sen-sr-title">{tr.t('dictation.globalShortcut')}</span>
          <span className="sen-sr-desc">
            {recordingTarget === 'primary'
              ? tr.t('dictation.shortcut.listeningEsc')
              : tr.t('dictation.shortcut.primaryDesc')}
          </span>
        </div>

        <div className="sen-sr-controls">
          <bdi dir="ltr" className="sen-keycap-cluster" data-testid="shortcut-keycaps">
            {tokens.map((token, idx) => (
              <span key={`${token}-${idx}`} className="sen-keycap-item">
                {idx > 0 ? <span className="sen-keycap-plus">+</span> : null}
                <kbd className="sen-kbd">{token}</kbd>
              </span>
            ))}
          </bdi>

          <button
            type="button"
            className={`sen-ob-btn sen-ob-btn--sm motion-snappy ${
              recordingTarget === 'primary' ? 'sen-ob-btn--primary' : 'sen-ob-btn--secondary'
            }`}
            aria-pressed={recordingTarget === 'primary'}
            data-testid="shortcut-record-btn"
            onClick={() => {
              setWarning(null);
              setRecordingTarget((prev) => (prev === 'primary' ? null : 'primary'));
            }}
          >
            {justSaved && recordingTarget !== 'primary' ? (
              <CheckIcon size={14} />
            ) : (
              <KeyboardIcon size={14} />
            )}
            <span>
              {recordingTarget === 'primary'
                ? tr.t('dictation.shortcut.listeningEsc')
                : justSaved
                  ? tr.t('dictation.shortcut.saved')
                  : tr.t('dictation.shortcut.recordKey')}
            </span>
          </button>
        </div>
      </div>

      {value.isModifierOnly ? (
        <div className="sen-sr-row">
          <div className="sen-sr-label-col">
            <span className="sen-sr-title">{tr.t('dictation.shortcut.modifierSide')}</span>
            <span className="sen-sr-desc">
              {isRu
                ? 'Ограничить срабатывание левым, правым или любым модификатором'
                : 'Scope single-modifier detection to left, right, or either side'}
            </span>
          </div>
          <div
            className="sen-segmented-pill"
            role="radiogroup"
            aria-label={tr.t('dictation.shortcut.modifierSide')}
            data-testid="shortcut-side-selector"
          >
            {SIDES.map((side) => {
              const selected = value.side === side;
              return (
                <button
                  key={side}
                  type="button"
                  role="radio"
                  aria-checked={selected}
                  className={`sen-seg-btn motion-snappy ${selected ? 'is-active' : ''}`}
                  onClick={() => {
                    onChange({ ...value, side });
                  }}
                >
                  {getSideLabel(side, tr)}
                </button>
              );
            })}
          </div>
        </div>
      ) : null}

      <div className="sen-sr-row sen-sr-row--stacked">
        <div className="sen-sr-label-col">
          <span className="sen-sr-title">{tr.t('dictation.shortcut.triggerMode')}</span>
          <span className="sen-sr-desc">{activeModeMeta.hint}</span>
        </div>
        <div
          className="sen-segmented-pill sen-segmented-pill--wrap"
          role="radiogroup"
          aria-label={tr.t('dictation.shortcut.triggerMode')}
          data-testid="shortcut-mode-selector"
        >
          {modes.map((m) => {
            const selected = mode === m.id;
            return (
              <button
                key={m.id}
                type="button"
                role="radio"
                aria-checked={selected}
                data-mode={m.id}
                className={`sen-seg-btn motion-snappy ${selected ? 'is-active' : ''}`}
                onClick={() => {
                  onModeChange(m.id);
                }}
              >
                {m.label}
              </button>
            );
          })}
        </div>
      </div>

      {showCancelKey ? (
        <div className="sen-sr-row">
          <div className="sen-sr-label-col">
            <span className="sen-sr-title">{tr.t('dictation.cancelKey')}</span>
            <span className="sen-sr-desc">{tr.t('dictation.mode.cancelShortcutDesc')}</span>
          </div>
          <div className="sen-sr-controls">
            <bdi dir="ltr" className="sen-keycap-cluster" data-testid="cancel-key-cap">
              <kbd className="sen-kbd">{cancelKey}</kbd>
            </bdi>
            {onCancelKeyChange ? (
              <>
                <button
                  type="button"
                  className={`sen-ob-btn sen-ob-btn--sm motion-snappy ${
                    recordingTarget === 'cancel' ? 'sen-ob-btn--primary' : 'sen-ob-btn--secondary'
                  }`}
                  aria-pressed={recordingTarget === 'cancel'}
                  data-testid="cancel-key-record-btn"
                  onClick={() => {
                    setWarning(null);
                    setRecordingTarget((prev) => (prev === 'cancel' ? null : 'cancel'));
                  }}
                >
                  <KeyboardIcon size={14} />
                  <span>
                    {recordingTarget === 'cancel'
                      ? tr.t('dictation.shortcut.listeningEsc')
                      : tr.t('dictation.shortcut.change')}
                  </span>
                </button>
                {cancelKey !== 'Escape' ? (
                  <button
                    type="button"
                    className="sen-ob-btn sen-ob-btn--ghost sen-ob-btn--sm motion-snappy"
                    data-testid="cancel-key-restore-btn"
                    onClick={() => {
                      onCancelKeyChange('Escape');
                    }}
                  >
                    <CloseXIcon size={14} />
                    <span>{tr.t('dictation.shortcut.restoreEsc')}</span>
                  </button>
                ) : null}
              </>
            ) : null}
          </div>
        </div>
      ) : null}

      {warning || doubleTapFallbackWarning ? (
        <div className="sen-sr-warning" role="status" data-testid="shortcut-warning">
          {warning ?? doubleTapFallbackWarning}
        </div>
      ) : null}
    </div>
  );
}
