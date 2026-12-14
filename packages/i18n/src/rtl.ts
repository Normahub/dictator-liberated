export type TextDirection = 'ltr' | 'rtl';

const RTL_LOCALES = new Set(['fa', 'ar', 'he', 'ur']);

export function isRtlLocale(locale: string): boolean {
  const base = locale.trim().toLowerCase().split(/[-_]/)[0] ?? '';
  return RTL_LOCALES.has(base);
}

export function getDirection(locale: string): TextDirection {
  return isRtlLocale(locale) ? 'rtl' : 'ltr';
}

function escapeHtmlText(text: string): string {
  return text
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
    .replaceAll("'", '&#39;');
}

/**
 * Wraps technical LTR tokens (keycaps, API keys, URLs, hex fingerprints) in an
 * isolated `<bdi dir="ltr">...</bdi>` HTML element so RTL layout mirroring never
 * scrambles punctuation or alphanumeric ordering.
 */
export function formatBdiLtrHtml(value: string | number): string {
  return `<bdi dir="ltr">${escapeHtmlText(String(value))}</bdi>`;
}

/**
 * Wraps a technical LTR token with Unicode First Strong Isolate (FSI / LRI .. PDI)
 * markers for plain-text strings that cannot render HTML `<bdi>` elements.
 */
export function isolateLtrText(value: string | number): string {
  return `\u2066${String(value)}\u2069`;
}

export interface BdiLtrToken {
  readonly dir: 'ltr';
  readonly text: string;
}

export function makeLtrToken(value: string | number): BdiLtrToken {
  return {
    dir: 'ltr',
    text: String(value),
  };
}
