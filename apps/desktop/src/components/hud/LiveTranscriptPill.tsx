import { Fragment, useEffect, useMemo, useRef, type ReactNode } from 'react';
import { isRtlLocale } from '@dictator-liberated/i18n';
import { useMotion } from '../../theme';
import type { LiveTranscriptPillProps } from './types';

const RTL_CHAR_REGEX = /[\u0590-\u05FF\u0600-\u06FF\u0750-\u077F\u08A0-\u08FF]/;
const TECHNICAL_TOKEN_REGEX =
  /(https?:\/\/\S+|0x[0-9a-fA-F]+|[A-Z0-9]{4}(?:-[A-Z0-9]{4})+|\b(?:Ctrl|Alt|Shift|Super|Meta|Option|Esc|Escape|Tab|F[1-9]|F1[0-9]|F20)(?:\+[A-Za-z0-9]+)*\b|\/[A-Za-z0-9._/-]+|[A-Za-z0-9_-]+\.[A-Za-z0-9._-]+)/g;

interface WordRenderCursor {
  wordIndex: number;
  enteringOffset: number;
}

function renderPlainWords(
  segment: string,
  keyPrefix: string,
  prevWordCount: number,
  alwaysAnimate: boolean,
  reducedMotion: boolean,
  cursor: WordRenderCursor,
): ReactNode[] {
  const parts = segment.match(/\S+|\s+/g);
  if (!parts) {
    return [];
  }
  const nodes: ReactNode[] = [];
  for (let i = 0; i < parts.length; i += 1) {
    const piece = parts[i];
    if (!piece) {
      continue;
    }
    if (/^\s+$/.test(piece)) {
      nodes.push(<Fragment key={`${keyPrefix}-sp-${i}`}>{piece}</Fragment>);
      continue;
    }
    const idx = cursor.wordIndex;
    cursor.wordIndex += 1;
    const isEntering = !reducedMotion && (alwaysAnimate || idx >= prevWordCount);
    const delayMs = isEntering ? Math.min(cursor.enteringOffset * 38, 220) : 0;
    if (isEntering) {
      cursor.enteringOffset += 1;
    }
    nodes.push(
      <span
        key={`${keyPrefix}-w-${idx}`}
        className={`sen-hud-word ${isEntering ? 'is-entering' : ''}`.trim()}
        style={isEntering && delayMs > 0 ? { animationDelay: `${delayMs}ms` } : undefined}
      >
        {piece}
      </span>,
    );
  }
  return nodes;
}

function renderTextWithBdiAndTyping(
  text: string,
  isRtl: boolean,
  explicitTokens: readonly string[] | undefined,
  prevWordCount: number,
  alwaysAnimate: boolean,
  reducedMotion: boolean,
  cursor: WordRenderCursor,
  keyPrefix: string,
): ReactNode {
  if (!text) {
    return null;
  }

  const explicitSet = explicitTokens && explicitTokens.length > 0 ? new Set(explicitTokens) : null;

  if (!isRtl && !explicitSet) {
    return renderPlainWords(
      text,
      keyPrefix,
      prevWordCount,
      alwaysAnimate,
      reducedMotion,
      cursor,
    );
  }

  const escapedExplicit = explicitTokens
    ?.filter((token) => token.length > 0)
    .map((token) => token.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'));

  const combinedPattern =
    escapedExplicit && escapedExplicit.length > 0
      ? new RegExp(`(${escapedExplicit.join('|')}|${TECHNICAL_TOKEN_REGEX.source})`, 'g')
      : TECHNICAL_TOKEN_REGEX;

  const nodes: ReactNode[] = [];
  let lastIndex = 0;
  let match: RegExpExecArray | null = combinedPattern.exec(text);
  let keyIdx = 0;

  while (match !== null) {
    const start = match.index;
    const token = match[0];
    if (start > lastIndex) {
      nodes.push(
        <Fragment key={`${keyPrefix}-txt-${keyIdx++}`}>
          {renderPlainWords(
            text.slice(lastIndex, start),
            `${keyPrefix}-seg-${keyIdx}`,
            prevWordCount,
            alwaysAnimate,
            reducedMotion,
            cursor,
          )}
        </Fragment>,
      );
    }
    const idx = cursor.wordIndex;
    cursor.wordIndex += 1;
    const isEntering = !reducedMotion && (alwaysAnimate || idx >= prevWordCount);
    const delayMs = isEntering ? Math.min(cursor.enteringOffset * 38, 220) : 0;
    if (isEntering) {
      cursor.enteringOffset += 1;
    }
    if (isRtl || explicitSet?.has(token)) {
      nodes.push(
        <bdi
          key={`${keyPrefix}-bdi-${keyIdx++}`}
          dir="ltr"
          className={`sen-hud-bdi-token ${isEntering ? 'sen-hud-word is-entering' : ''}`.trim()}
          style={isEntering && delayMs > 0 ? { animationDelay: `${delayMs}ms` } : undefined}
        >
          {token}
        </bdi>,
      );
    } else {
      nodes.push(
        <span
          key={`${keyPrefix}-tok-${keyIdx++}`}
          className={`sen-hud-word ${isEntering ? 'is-entering' : ''}`.trim()}
          style={isEntering && delayMs > 0 ? { animationDelay: `${delayMs}ms` } : undefined}
        >
          {token}
        </span>,
      );
    }
    lastIndex = start + token.length;
    match = combinedPattern.exec(text);
  }

  if (lastIndex < text.length) {
    nodes.push(
      <Fragment key={`${keyPrefix}-tail-${keyIdx++}`}>
        {renderPlainWords(
          text.slice(lastIndex),
          `${keyPrefix}-tailseg-${keyIdx}`,
          prevWordCount,
          alwaysAnimate,
          reducedMotion,
          cursor,
        )}
      </Fragment>,
    );
  }

  return nodes;
}

function countWords(text: string): number {
  const trimmed = text.trim();
  if (!trimmed) {
    return 0;
  }
  return trimmed.split(/\s+/).length;
}

export function LiveTranscriptPill({
  committedText,
  volatileText = '',
  live = false,
  rtl,
  locale,
  ltrTokens,
  maxWidthPx = 540,
}: LiveTranscriptPillProps) {
  const { reducedMotion } = useMotion();
  const scrollerRef = useRef<HTMLDivElement | null>(null);
  const prevWordCountRef = useRef<number>(0);

  const isRtl = useMemo(() => {
    if (rtl !== undefined) {
      return rtl;
    }
    if (locale && isRtlLocale(locale)) {
      return true;
    }
    return RTL_CHAR_REGEX.test(`${committedText} ${volatileText}`);
  }, [rtl, locale, committedText, volatileText]);

  const hasContent = committedText.length > 0 || volatileText.length > 0;
  const totalWords = useMemo(
    () => countWords(committedText) + countWords(volatileText),
    [committedText, volatileText],
  );

  const prevWordCount = prevWordCountRef.current;

  useEffect(() => {
    if (!hasContent) {
      prevWordCountRef.current = 0;
      return;
    }
    prevWordCountRef.current = totalWords;
  }, [hasContent, totalWords]);

  useEffect(() => {
    const el = scrollerRef.current;
    if (!el) {
      return;
    }
    if (typeof el.scrollTo === 'function') {
      el.scrollTo({
        top: el.scrollHeight,
        behavior: reducedMotion ? 'auto' : 'smooth',
      });
    } else {
      el.scrollTop = el.scrollHeight;
    }
  }, [committedText, volatileText, reducedMotion]);

  const { renderedCommitted, renderedVolatile } = useMemo(() => {
    const cursor: WordRenderCursor = { wordIndex: 0, enteringOffset: 0 };
    const committed = renderTextWithBdiAndTyping(
      committedText,
      isRtl,
      ltrTokens,
      prevWordCount,
      false,
      reducedMotion,
      cursor,
      'c',
    );
    const volatile = renderTextWithBdiAndTyping(
      volatileText,
      isRtl,
      ltrTokens,
      prevWordCount,
      live,
      reducedMotion,
      cursor,
      'v',
    );
    return { renderedCommitted: committed, renderedVolatile: volatile };
  }, [committedText, volatileText, isRtl, ltrTokens, prevWordCount, live, reducedMotion]);

  if (!hasContent) {
    return null;
  }

  return (
    <div
      className={`sen-hud-pill motion-hud ${isRtl ? 'is-rtl' : 'is-ltr'} ${live ? 'is-live' : ''} ${reducedMotion ? 'is-reduced-motion' : ''}`.trim()}
      data-layer="LiveTranscriptPill"
      data-testid="live-transcript-pill"
      data-live={live ? 'true' : 'false'}
      dir={isRtl ? 'rtl' : 'ltr'}
      style={{ maxWidth: `${maxWidthPx}px`, overflow: 'visible' }}
      aria-live="polite"
      aria-atomic="false"
    >
      <div ref={scrollerRef} className="sen-hud-pill-track">
        {committedText ? (
          <span className="sen-hud-text-committed" data-part="committed">
            {renderedCommitted}
          </span>
        ) : null}
        {committedText && volatileText ? ' ' : null}
        {volatileText ? (
          <span className="sen-hud-text-volatile" data-part="volatile">
            {renderedVolatile}
          </span>
        ) : null}
        {live && !reducedMotion ? (
          <span
            className="sen-hud-typing-caret"
            data-testid="live-transcript-caret"
            aria-hidden="true"
          />
        ) : null}
      </div>
    </div>
  );
}
