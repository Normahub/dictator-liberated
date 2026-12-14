import { EN_CATALOG } from './locales/en.js';
import { RU_CATALOG } from './locales/ru.js';
import { UK_CATALOG } from './locales/uk.js';
import { ES_CATALOG } from './locales/es.js';
import { IT_CATALOG } from './locales/it.js';
import { FA_CATALOG } from './locales/fa.js';
import type { LocaleCatalog, TranslationKey } from './catalog.js';
import type { SupportedLocale } from './plurals.js';
import { formatBdiLtrHtml, isRtlLocale } from './rtl.js';

export const MAX_DIAGNOSTIC_RECURSION_DEPTH = 8;
export const MIN_TEMPLATE_LITERAL_CHARS = 6;

export type DiagnosticBdiFormat = 'auto' | 'html' | 'none';

export interface TranslateDiagnosticOptions {
  /**
   * Maximum nested argument recursion depth (capped at 8 per spec Section 3.3).
   * Depth 0 is the outer message; depths 1..8 are nested arguments.
   */
  readonly maxDepth?: number;
  /**
   * Controls wrapping of internal technical spans in `<bdi dir="ltr">...</bdi>`.
   * - `'auto'` (default): wraps technical spans in RTL locales (`fa`).
   * - `'html'`: always wraps technical spans in `<bdi dir="ltr">...</bdi>`.
   * - `'none'`: leaves technical spans unwrapped as plain text.
   */
  readonly bdiFormat?: DiagnosticBdiFormat;
}

export interface DiagnosticSegment {
  readonly text: string;
  readonly isTechnical: boolean;
  readonly dir?: 'ltr';
}

export interface CompiledDiagnosticTemplate {
  readonly key: TranslationKey;
  readonly englishTemplate: string;
  readonly regex: RegExp;
  readonly placeholderNames: readonly string[];
  readonly literalCharCount: number;
}

const LOCALE_MAP: Record<SupportedLocale, LocaleCatalog> = {
  en: EN_CATALOG,
  ru: RU_CATALOG,
  uk: UK_CATALOG,
  es: ES_CATALOG,
  it: IT_CATALOG,
  fa: FA_CATALOG,
};

const PLACEHOLDER_REGEX = /\{([a-zA-Z0-9_]+)\}/g;

const RECURSIVE_ARG_NAMES = new Set([
  'reason',
  'detail',
  'feature',
  'target',
]);

const TECHNICAL_ARG_NAMES = new Set([
  'endpoint',
  'path',
  'host',
  'port',
  'arch',
  'version',
  'command',
  'name',
  'envVar',
  'code',
  'status',
  'sender',
  'server',
  'plugin',
  'pack',
  'engine',
  'provider',
]);

const NUMERIC_ARG_NAMES = new Set([
  'pct',
  'attempt',
  'max',
  'backoff',
  'seconds',
  'hours',
  'used',
  'limit',
  'count',
  'depth',
  'step',
  'stageNum',
]);

/**
 * Regex matching technical LTR spans inside prose:
 * - URLs (https://..., http://..., ws://..., wss://..., unix://...)
 * - Unix/Windows filesystem paths (/var/log/..., ~/..., C:\...)
 * - Host/socket:port tokens (vsock:8642, 127.0.0.1:8080, localhost:11434)
 * - IPv4 addresses
 * - Semver / tagged versions (v1.9.5, v2.4.1) and architectures (x86_64)
 * - Hex fingerprints / tokens / pairing codes (9F2A:4C81:E01B:77D4, 0x9F2A, K7MX-9QRT)
 * - HTTP status codes (HTTP 403, HTTP 409, HTTP 429, HTTP 503)
 * - UPPER_SNAKE_CASE identifiers (GITHUB_API_TOKEN)
 * - Crypto algorithms (HMAC-SHA256, SHA-256, Ed25519, DSA-SHA1)
 * - CLI binaries & systemd units (dictator-liberated-setup-helper, agent-gateway.service)
 */
const TECHNICAL_SPAN_REGEX =
  /(?:https?|wss?|unix):\/\/[^\s<>()]+|(?:~\/|\/[a-zA-Z0-9._-]+(?:\/[a-zA-Z0-9._-]+)+|[A-Za-z]:\\[^\s<>()]+)|(?:vsock|localhost|(?:\d{1,3}\.){3}\d{1,3}):\d{1,5}|(?:\d{1,3}\.){3}\d{1,3}|HTTP\s+\d{3}|0x[0-9a-fA-F]+|[0-9A-Fa-f]{4}(?::[0-9A-Fa-f]{4}){2,}|[A-Z][A-Z0-9_]{3,}(?:_[A-Z0-9]+)+|[A-Z0-9]{4}-[A-Z0-9]{4}|\bv\d+\.\d+(?:\.\d+)?(?:-[a-zA-Z0-9.-]+)?\b|\b(?:HMAC-SHA256|SHA-256|Ed25519|DSA-SHA1|x86_64)\b|[a-z0-9-]+(?:\.service|\.json|\.jsonl|\.img|\.zip)|dictator-liberated-[a-z0-9-]+/g;

function normalizeDiagLocale(localeInput?: string | null): SupportedLocale {
  if (!localeInput) {
    return 'en';
  }
  const base = localeInput.trim().toLowerCase().split(/[-_]/)[0] ?? '';
  if (base === 'en' || base === 'ru' || base === 'uk' || base === 'es' || base === 'it' || base === 'fa') {
    return base;
  }
  return 'en';
}

function escapeRegexLiteral(literal: string): string {
  return literal.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

/**
 * Counts non-whitespace literal characters outside `{placeholder}` tokens.
 * Templates containing placeholders must have `>= 6` literal characters.
 */
export function countTemplateLiteralChars(template: string): number {
  const withoutPlaceholders = template.replace(PLACEHOLDER_REGEX, '');
  return withoutPlaceholders.replace(/\s+/g, '').length;
}

/**
 * Compiles an English core diagnostic/progress/error template into an anchored
 * regular expression, enforcing the `>= 6` literal-character invariant when
 * placeholders are present.
 */
export function compileDiagnosticTemplate(
  key: TranslationKey,
  englishTemplate: string,
): CompiledDiagnosticTemplate {
  const placeholderNames: string[] = [];
  let pattern = '^';
  let lastIndex = 0;

  PLACEHOLDER_REGEX.lastIndex = 0;
  let match = PLACEHOLDER_REGEX.exec(englishTemplate);
  while (match !== null) {
    const literalPart = englishTemplate.slice(lastIndex, match.index);
    pattern += escapeRegexLiteral(literalPart);
    const placeholderName = match[1];
    if (placeholderName) {
      placeholderNames.push(placeholderName);
    }
    const afterPlaceholder = englishTemplate.slice(match.index + match[0].length);
    // Use greedy capture if this is the final token, non-greedy if literal text follows
    pattern += afterPlaceholder.length === 0 ? '(.+)' : '(.+?)';
    lastIndex = match.index + match[0].length;
    match = PLACEHOLDER_REGEX.exec(englishTemplate);
  }

  pattern += escapeRegexLiteral(englishTemplate.slice(lastIndex));
  pattern += '$';

  const literalCharCount = countTemplateLiteralChars(englishTemplate);
  if (placeholderNames.length > 0 && literalCharCount < MIN_TEMPLATE_LITERAL_CHARS) {
    throw new Error(
      `Diagnostic template '${key}' has only ${literalCharCount} literal non-whitespace chars; minimum ${MIN_TEMPLATE_LITERAL_CHARS} required when placeholders exist.`,
    );
  }

  return {
    key,
    englishTemplate,
    regex: new RegExp(pattern),
    placeholderNames,
    literalCharCount,
  };
}

const DIAGNOSTIC_TEMPLATE_KEYS: readonly TranslationKey[] = (
  Object.keys(EN_CATALOG) as TranslationKey[]
).filter((key) => key.startsWith('diag.tpl.') || key.startsWith('diag.exact.'));

/**
 * Precompiled templates ordered from most specific (exact matches, then most
 * literal characters) to least specific so generic templates never shadow
 * specific ones.
 */
export const DIAGNOSTIC_TEMPLATES: readonly CompiledDiagnosticTemplate[] = DIAGNOSTIC_TEMPLATE_KEYS
  .map((key) => {
    const raw = EN_CATALOG[key];
    if (typeof raw !== 'string') {
      throw new Error(`Diagnostic template '${key}' must be a string.`);
    }
    return compileDiagnosticTemplate(key, raw);
  })
  .sort((a, b) => {
    if (a.placeholderNames.length === 0 && b.placeholderNames.length > 0) {
      return -1;
    }
    if (b.placeholderNames.length === 0 && a.placeholderNames.length > 0) {
      return 1;
    }
    if (b.literalCharCount !== a.literalCharCount) {
      return b.literalCharCount - a.literalCharCount;
    }
    return b.englishTemplate.length - a.englishTemplate.length;
  });

function shouldWrapTechnicalBdi(locale: SupportedLocale, format: DiagnosticBdiFormat): boolean {
  if (format === 'html') {
    return true;
  }
  if (format === 'none') {
    return false;
  }
  return isRtlLocale(locale);
}

/**
 * Protects internal technical tokens inside text by wrapping them in
 * `<bdi dir="ltr">...</bdi>` without double-wrapping existing `<bdi>` spans.
 */
export function protectTechnicalSpans(text: string): string {
  if (!text) {
    return text;
  }
  const bdiChunks = text.split(/(<bdi\b[^>]*>.*?<\/bdi>)/g);
  return bdiChunks
    .map((chunk) => {
      if (chunk.startsWith('<bdi')) {
        return chunk;
      }
      return chunk.replace(TECHNICAL_SPAN_REGEX, (token) => formatBdiLtrHtml(token));
    })
    .join('');
}

function splitTechnicalSpans(text: string): DiagnosticSegment[] {
  if (!text) {
    return [];
  }
  const segments: DiagnosticSegment[] = [];
  TECHNICAL_SPAN_REGEX.lastIndex = 0;
  let lastIdx = 0;
  let match = TECHNICAL_SPAN_REGEX.exec(text);
  while (match !== null) {
    if (match.index > lastIdx) {
      segments.push({ text: text.slice(lastIdx, match.index), isTechnical: false });
    }
    segments.push({ text: match[0], isTechnical: true, dir: 'ltr' });
    lastIdx = match.index + match[0].length;
    match = TECHNICAL_SPAN_REGEX.exec(text);
  }
  if (lastIdx < text.length) {
    segments.push({ text: text.slice(lastIdx), isTechnical: false });
  }
  return segments;
}

function translateKnownEnumArg(
  argName: string,
  value: string,
  locale: SupportedLocale,
): string | null {
  if (locale === 'en') {
    return null;
  }

  const lower = value.trim().toLowerCase();
  const catalog = LOCALE_MAP[locale];

  if (argName === 'stage') {
    const stageKey = `plugins.install.stage.${lower}` as TranslationKey;
    if (stageKey in catalog) {
      const entry = catalog[stageKey];
      if (typeof entry === 'string') {
        return entry;
      }
    }
  }

  if (argName === 'stepName') {
    const stepKey = `home.vmStep.${lower}` as TranslationKey;
    if (stepKey in catalog) {
      const entry = catalog[stepKey];
      if (typeof entry === 'string') {
        return entry.replace(/^[\d\u06F0-\u06F9]+[.\s\u06F0-\u06F9]*/, '').trim();
      }
    }
  }

  return null;
}

function formatTechnicalArg(value: string, wrapBdi: boolean): string {
  if (!wrapBdi) {
    return value;
  }
  if (value.startsWith('<bdi')) {
    return value;
  }
  return formatBdiLtrHtml(value);
}

function translateRecursive(
  message: string,
  locale: SupportedLocale,
  depth: number,
  maxDepth: number,
  wrapBdi: boolean,
): string {
  const trimmed = message.trim();
  if (!trimmed) {
    return message;
  }

  if (depth > maxDepth) {
    return wrapBdi ? protectTechnicalSpans(trimmed) : trimmed;
  }

  for (const compiled of DIAGNOSTIC_TEMPLATES) {
    const match = compiled.regex.exec(trimmed);
    if (!match) {
      continue;
    }

    const localizedTemplate = LOCALE_MAP[locale][compiled.key];
    if (typeof localizedTemplate !== 'string') {
      continue;
    }

    if (compiled.placeholderNames.length === 0) {
      return wrapBdi ? protectTechnicalSpans(localizedTemplate) : localizedTemplate;
    }

    const resolvedArgs: Record<string, string> = {};
    for (let i = 0; i < compiled.placeholderNames.length; i += 1) {
      const name = compiled.placeholderNames[i];
      const rawValue = match[i + 1];
      if (!name || rawValue === undefined) {
        continue;
      }

      const enumTranslated = translateKnownEnumArg(name, rawValue, locale);
      if (enumTranslated !== null) {
        resolvedArgs[name] = wrapBdi ? protectTechnicalSpans(enumTranslated) : enumTranslated;
        continue;
      }

      if (NUMERIC_ARG_NAMES.has(name)) {
        resolvedArgs[name] = rawValue;
        continue;
      }

      if (TECHNICAL_ARG_NAMES.has(name)) {
        resolvedArgs[name] = formatTechnicalArg(rawValue, wrapBdi);
        continue;
      }

      // Guard against non-progress cycles; recurse on nested prose/diagnostic arguments
      if (
        rawValue !== trimmed &&
        (RECURSIVE_ARG_NAMES.has(name) || depth < maxDepth)
      ) {
        resolvedArgs[name] = translateRecursive(
          rawValue,
          locale,
          depth + 1,
          maxDepth,
          wrapBdi,
        );
      } else {
        resolvedArgs[name] = wrapBdi ? protectTechnicalSpans(rawValue) : rawValue;
      }
    }

    const rendered = localizedTemplate.replace(PLACEHOLDER_REGEX, (token, name: string) => {
      return resolvedArgs[name] ?? token;
    });

    return wrapBdi ? protectTechnicalSpans(rendered) : rendered;
  }

  return wrapBdi ? protectTechnicalSpans(trimmed) : trimmed;
}

/**
 * Translates an English diagnostic, progress, or error message from the Rust core
 * into the target locale using compiled English templates and bounded recursive
 * argument resolution (up to `MAX_DIAGNOSTIC_RECURSION_DEPTH = 8`).
 *
 * In RTL locales (or when `bdiFormat: 'html'`), technical spans (URLs, paths,
 * ports, hex tokens, error codes, env vars) are wrapped in `<bdi dir="ltr">...</bdi>`.
 */
export function translateDiagnostic(
  message: string,
  localeInput?: string | null,
  options?: TranslateDiagnosticOptions,
): string {
  const locale = normalizeDiagLocale(localeInput);
  const requestedDepth = options?.maxDepth ?? MAX_DIAGNOSTIC_RECURSION_DEPTH;
  const maxDepth = Math.max(0, Math.min(requestedDepth, MAX_DIAGNOSTIC_RECURSION_DEPTH));
  const bdiFormat = options?.bdiFormat ?? 'auto';
  const wrapBdi = shouldWrapTechnicalBdi(locale, bdiFormat);

  return translateRecursive(message, locale, 0, maxDepth, wrapBdi);
}

/**
 * Translates an English diagnostic string and returns structured LTR/natural
 * segments so React components can render `<bdi dir="ltr">` elements directly
 * without `dangerouslySetInnerHTML`.
 */
export function translateDiagnosticSegments(
  message: string,
  localeInput?: string | null,
  options?: Omit<TranslateDiagnosticOptions, 'bdiFormat'>,
): readonly DiagnosticSegment[] {
  const plain = translateDiagnostic(message, localeInput, {
    ...options,
    bdiFormat: 'none',
  });
  return splitTechnicalSpans(plain);
}
