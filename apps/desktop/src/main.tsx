import '@dictator-liberated/design-tokens/tokens.css';
import { Component, StrictMode, Suspense, type ErrorInfo, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { invoke } from '@tauri-apps/api/core';
import { AppShell, I18nProvider } from './App';
import { BridgeProvider } from './bridge';
import { MotionProvider, ThemeProvider } from './theme';
import './styles.css';

function hasTauriInternals(): boolean {
  return (
    typeof window !== 'undefined' &&
    typeof (window as Window & { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ !==
      'undefined'
  );
}

function forwardFrontendError(source: string, message: string, stack?: string | null): void {
  if (!hasTauriInternals()) return;
  try {
    void invoke('log_frontend_error', {
      source,
      message: message.slice(0, 4000),
      stack: stack ? stack.slice(0, 8000) : null,
    }).catch(() => undefined);
  } catch {
    // Best-effort only; never throw from global error handler
  }
}

interface RootErrorBoundaryProps {
  readonly children: ReactNode;
}

interface RootErrorBoundaryState {
  readonly error: Error | null;
  readonly componentStack: string | null;
}

class RootErrorBoundary extends Component<RootErrorBoundaryProps, RootErrorBoundaryState> {
  public override state: RootErrorBoundaryState = {
    error: null,
    componentStack: null,
  };

  public static getDerivedStateFromError(error: Error): RootErrorBoundaryState {
    return { error, componentStack: null };
  }

  public override componentDidCatch(error: Error, info: ErrorInfo): void {
    console.error('[Dictator] Uncaught React render error:', error, info.componentStack);
    const combinedStack = [error.stack, info.componentStack]
      .filter((part): part is string => Boolean(part && part.trim().length > 0))
      .join('\n\n');
    forwardFrontendError(
      'react.error_boundary',
      error.message || String(error),
      combinedStack || null,
    );
    this.setState({ componentStack: info.componentStack ?? null });
  }

  public override render(): ReactNode {
    const { error, componentStack } = this.state;
    if (!error) {
      return this.props.children;
    }

    const detailsText = [error.stack || error.message, componentStack]
      .filter((part): part is string => Boolean(part && part.trim().length > 0))
      .join('\n\n');

    return (
      <div
        role="alert"
        data-testid="root-error-boundary"
        style={{
          minHeight: '100vh',
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'center',
          padding: 24,
          background: 'var(--bg-canvas, #121318)',
          color: 'var(--text-primary, #f3f4f6)',
          fontFamily: 'var(--font-sans, system-ui, -apple-system, sans-serif)',
        }}
      >
        <div
          style={{
            width: '100%',
            maxWidth: 520,
            borderRadius: 14,
            border: '1px solid var(--border-subtle, rgba(255,255,255,0.12))',
            background: 'var(--bg-surface, #1a1c24)',
            padding: 24,
            boxShadow: '0 16px 40px rgba(0, 0, 0, 0.35)',
            display: 'flex',
            flexDirection: 'column',
            gap: 14,
          }}
        >
          <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
            <h1 style={{ margin: 0, fontSize: 18, fontWeight: 650 }}>
              Something went wrong
            </h1>
            <p
              style={{
                margin: 0,
                fontSize: 13.5,
                lineHeight: 1.5,
                color: 'var(--text-secondary, #a1a7b8)',
              }}
            >
              Dictator encountered an unexpected interface error. Reload the window to recover.
            </p>
          </div>

          <div style={{ display: 'flex', gap: 10, alignItems: 'center' }}>
            <button
              type="button"
              onClick={() => {
                window.location.reload();
              }}
              style={{
                border: 0,
                borderRadius: 8,
                padding: '8px 16px',
                fontSize: 13,
                fontWeight: 600,
                cursor: 'pointer',
                background: 'var(--accent-primary, #3b82f6)',
                color: '#ffffff',
              }}
            >
              Reload
            </button>
          </div>

          <details
            style={{
              borderRadius: 8,
              border: '1px solid var(--border-subtle, rgba(255,255,255,0.1))',
              background: 'var(--bg-elevated, rgba(0,0,0,0.22))',
              padding: '8px 12px',
              fontSize: 12,
              color: 'var(--text-secondary, #a1a7b8)',
            }}
          >
            <summary style={{ cursor: 'pointer', fontWeight: 600, userSelect: 'none' }}>
              Error details
            </summary>
            <pre
              style={{
                margin: '8px 0 0',
                whiteSpace: 'pre-wrap',
                wordBreak: 'break-word',
                fontFamily: 'var(--font-mono, ui-monospace, SFMono-Regular, monospace)',
                fontSize: 11.5,
                maxHeight: 220,
                overflow: 'auto',
              }}
            >
              {detailsText || 'Unknown error'}
            </pre>
          </details>
        </div>
      </div>
    );
  }
}

if (typeof window !== 'undefined') {
  window.addEventListener('error', (event) => {
    const err = event.error instanceof Error ? event.error : null;
    const message = err?.message || event.message || 'Unknown error';
    const stack =
      err?.stack ||
      (event.filename ? `${event.filename}:${event.lineno}:${event.colno}` : null);
    console.error('[Dictator] Unhandled window error:', event.error ?? message);
    forwardFrontendError('window.error', message, stack);
  });

  window.addEventListener('unhandledrejection', (event) => {
    const reason = event.reason;
    let message = 'Unhandled promise rejection';
    let stack: string | null = null;
    if (reason instanceof Error) {
      message = reason.message || reason.name || message;
      stack = reason.stack ?? null;
    } else if (typeof reason === 'string') {
      message = reason;
    } else if (reason !== undefined && reason !== null) {
      try {
        message = JSON.stringify(reason);
      } catch {
        message = String(reason);
      }
    }
    console.error('[Dictator] Unhandled promise rejection:', reason);
    forwardFrontendError('window.unhandledrejection', message, stack);
  });
}

if (typeof window !== 'undefined' && typeof document !== 'undefined') {
  const params = new URLSearchParams(window.location.search);
  const winMode = params.get('window');
  if (
    winMode === 'dictation_hud' ||
    winMode === 'tray_popover' ||
    winMode === 'permission_guide' ||
    winMode === 'confirm_overlay' ||
    winMode === 'reply_toast'
  ) {
    document.documentElement.dataset.overlayWindow = 'true';
  }
}

const rootElement = document.getElementById('root');
if (!rootElement) {
  throw new Error('Root mount element #root not found');
}

createRoot(rootElement).render(
  <StrictMode>
    <ThemeProvider defaultMode="system">
      <MotionProvider defaultPreference="system">
        <I18nProvider defaultLocale="en">
          <BridgeProvider>
            <RootErrorBoundary>
              <Suspense fallback={null}>
                <AppShell />
              </Suspense>
            </RootErrorBoundary>
          </BridgeProvider>
        </I18nProvider>
      </MotionProvider>
    </ThemeProvider>
  </StrictMode>,
);
