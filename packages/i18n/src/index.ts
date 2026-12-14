import { getPluralCategory, selectPlural, type PluralForms, type SupportedLocale } from './plurals.js';
import { getDirection, isRtlLocale, type TextDirection } from './rtl.js';
import type { LocaleCatalog, TranslationKey } from './catalog.js';
import { EN_CATALOG } from './locales/en.js';
import { RU_CATALOG } from './locales/ru.js';
import { UK_CATALOG } from './locales/uk.js';
import { ES_CATALOG } from './locales/es.js';
import { IT_CATALOG } from './locales/it.js';
import { FA_CATALOG } from './locales/fa.js';

export * from './plurals.js';
export * from './rtl.js';
export * from './catalog.js';
export * from './reverse_diag.js';
export { EN_CATALOG, RU_CATALOG, UK_CATALOG, ES_CATALOG, IT_CATALOG, FA_CATALOG };

export const SUPPORTED_LOCALES = ['en', 'ru', 'uk', 'es', 'it', 'fa'] as const;
export const DEFAULT_LOCALE: SupportedLocale = 'en';

export interface LocaleInfo {
  readonly code: SupportedLocale;
  readonly nativeName: string;
  readonly englishName: string;
  readonly direction: TextDirection;
}

export const LOCALE_METADATA: Record<SupportedLocale, LocaleInfo> = {
  en: { code: 'en', nativeName: 'English', englishName: 'English', direction: 'ltr' },
  ru: { code: 'ru', nativeName: 'Русский', englishName: 'Russian', direction: 'ltr' },
  uk: { code: 'uk', nativeName: 'Українська', englishName: 'Ukrainian', direction: 'ltr' },
  es: { code: 'es', nativeName: 'Español', englishName: 'Spanish', direction: 'ltr' },
  it: { code: 'it', nativeName: 'Italiano', englishName: 'Italian', direction: 'ltr' },
  fa: { code: 'fa', nativeName: 'فارسی', englishName: 'Persian', direction: 'rtl' },
} as const;

export function isSupportedLocale(locale: string): locale is SupportedLocale {
  return (SUPPORTED_LOCALES as readonly string[]).includes(locale);
}

export function normalizeLocale(input?: string | null): SupportedLocale {
  if (!input) {
    return DEFAULT_LOCALE;
  }
  const normalized = input.trim().toLowerCase().split(/[-_]/)[0] ?? '';
  return isSupportedLocale(normalized) ? normalized : DEFAULT_LOCALE;
}

export const CATALOGS: Record<SupportedLocale, LocaleCatalog> = {
  en: EN_CATALOG,
  ru: RU_CATALOG,
  uk: UK_CATALOG,
  es: ES_CATALOG,
  it: IT_CATALOG,
  fa: FA_CATALOG,
};

export type TranslationParams = Record<string, string | number>;

function interpolate(template: string, params?: TranslationParams): string {
  if (!params) {
    return template;
  }
  return template.replace(/\{([a-zA-Z0-9_]+)\}/g, (match, token: string) => {
    const value = params[token];
    return value === undefined ? match : String(value);
  });
}

function isPluralForms(entry: unknown): entry is PluralForms {
  return typeof entry === 'object' && entry !== null && 'other' in entry;
}

export function translate(
  locale: string,
  key: TranslationKey,
  params?: TranslationParams,
): string {
  const resolvedLocale = normalizeLocale(locale);
  const localizedCatalog: Partial<LocaleCatalog> = CATALOGS[resolvedLocale];
  const localizedEntry = localizedCatalog[key];
  const entry = localizedEntry ?? EN_CATALOG[key];

  if (isPluralForms(entry)) {
    const rawCount = params?.count;
    const count = typeof rawCount === 'number' ? rawCount : Number(rawCount ?? 0);
    const activeLocale = localizedEntry ? resolvedLocale : DEFAULT_LOCALE;
    const template = selectPlural(activeLocale, count, entry);
    return interpolate(template, { ...params, count });
  }

  if (typeof entry !== 'string') {
    return key;
  }

  return interpolate(entry, params);
}

export interface Translator {
  readonly locale: SupportedLocale;
  readonly direction: TextDirection;
  readonly isRtl: boolean;
  t: (key: TranslationKey, params?: TranslationParams) => string;
  pluralCategory: (count: number) => ReturnType<typeof getPluralCategory>;
}

export function createTranslator(localeInput?: string | null): Translator {
  const locale = normalizeLocale(localeInput);
  return {
    locale,
    direction: getDirection(locale),
    isRtl: isRtlLocale(locale),
    t: (key, params) => translate(locale, key, params),
    pluralCategory: (count) => getPluralCategory(locale, count),
  };
}
