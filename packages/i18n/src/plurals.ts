export type SupportedLocale = 'en' | 'ru' | 'uk' | 'es' | 'it' | 'fa';

export type PluralCategory = 'one' | 'few' | 'many' | 'other';

export type PluralForms = Partial<Record<PluralCategory, string>> & {
  readonly other: string;
};

interface CldrOperands {
  readonly n: number;
  readonly i: number;
  readonly v: number;
}

function getOperands(count: number): CldrOperands {
  if (!Number.isFinite(count)) {
    return { n: 0, i: 0, v: 0 };
  }
  const n = Math.abs(count);
  const str = n.toString();
  const dotIdx = str.indexOf('.');
  if (dotIdx === -1) {
    return { n, i: Math.trunc(n), v: 0 };
  }
  const frac = str.slice(dotIdx + 1);
  return {
    n,
    i: Math.trunc(n),
    v: frac.length,
  };
}

/**
 * Full CLDR cardinal plural category resolver for v1 supported locales:
 * `en`, `ru`, `uk`, `es`, `it`, `fa`.
 */
export function getPluralCategory(locale: string, count: number): PluralCategory {
  const base = locale.toLowerCase().split(/[-_]/)[0] ?? 'en';
  const { n, i, v } = getOperands(count);

  switch (base) {
    case 'ru':
    case 'uk': {
      if (v === 0) {
        const mod10 = i % 10;
        const mod100 = i % 100;
        if (mod10 === 1 && mod100 !== 11) {
          return 'one';
        }
        if (mod10 >= 2 && mod10 <= 4 && !(mod100 >= 12 && mod100 <= 14)) {
          return 'few';
        }
        if (
          mod10 === 0 ||
          (mod10 >= 5 && mod10 <= 9) ||
          (mod100 >= 11 && mod100 <= 14)
        ) {
          return 'many';
        }
      }
      return 'other';
    }

    case 'fa': {
      // CLDR Persian: i = 0 or n = 1 -> one; everything else -> other
      if (i === 0 || n === 1) {
        return 'one';
      }
      return 'other';
    }

    case 'es': {
      if (n === 1) {
        return 'one';
      }
      if (v === 0 && i !== 0 && i % 1_000_000 === 0) {
        return 'many';
      }
      return 'other';
    }

    case 'it':
    case 'en':
    default: {
      if (i === 1 && v === 0) {
        return 'one';
      }
      return 'other';
    }
  }
}

export function selectPlural(
  locale: string,
  count: number,
  forms: PluralForms,
): string {
  const category = getPluralCategory(locale, count);
  return forms[category] ?? forms.other;
}
