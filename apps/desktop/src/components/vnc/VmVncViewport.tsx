import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type KeyboardEvent,
  type MouseEvent,
  type WheelEvent,
} from 'react';
import type { VmPhase } from '../../bridge/types';
import {
  RfbClient,
  domKeyToX11Keysym,
  type RfbConnectionState,
} from './rfbClient';

export interface VmVncViewportProps {
  readonly wsUrl: string | null | undefined;
  readonly vmPhase: VmPhase;
  readonly takeoverActive: boolean;
  readonly releaseChord?: string;
  readonly testId?: string;
  readonly className?: string;
  readonly ariaLabel?: string;
  readonly locale?: string;
  readonly width?: number;
  readonly height?: number;
  readonly onEngageTakeover?: () => void;
  readonly onReleaseTakeover?: () => void;
  readonly onConnectionChange?: (state: RfbConnectionState) => void;
}

/**
 * Converts DOM `MouseEvent.buttons` bitmask (1=left, 2=right, 4=middle)
 * to RFB PointerEvent button mask (1=left, 2=middle, 4=right).
 */
function domButtonsToRfbMask(domButtons: number): number {
  let mask = 0;
  if ((domButtons & 1) !== 0) mask |= 1; // Left
  if ((domButtons & 4) !== 0) mask |= 2; // Middle
  if ((domButtons & 2) !== 0) mask |= 4; // Right
  return mask;
}

function drawMonochromeFallback(
  canvas: HTMLCanvasElement,
  vmPhase: VmPhase,
  takeoverActive: boolean,
  connState: RfbConnectionState,
  releaseChord: string,
  isRu: boolean,
): void {
  if (typeof navigator !== 'undefined' && navigator.userAgent.toLowerCase().includes('jsdom')) {
    return;
  }
  let ctx: CanvasRenderingContext2D | null = null;
  try {
    ctx = canvas.getContext('2d');
  } catch {
    ctx = null;
  }
  if (!ctx) return;

  const w = canvas.width || 960;
  const h = canvas.height || 600;

  // Pure achromatic monochrome surface (#0f0f0f / #171717 / #f5f5f5)
  ctx.fillStyle = '#0f0f0f';
  ctx.fillRect(0, 0, w, h);

  ctx.fillStyle = '#171717';
  ctx.fillRect(0, 0, w, 32);

  ctx.strokeStyle = '#262626';
  ctx.lineWidth = 1;
  ctx.strokeRect(0.5, 0.5, Math.max(0, w - 1), Math.max(0, h - 1));

  ctx.fillStyle = '#f5f5f5';
  ctx.font = '600 13px monospace';
  ctx.fillText(isRu ? 'Виртуальный рабочий стол Dictator' : 'Dictator Virtual Desktop', 14, 21);

  const linkLabel =
    connState === 'connecting'
      ? isRu
        ? 'Подключение к VNC-экрану VM…'
        : 'Connecting to guest VNC display…'
      : connState === 'error'
        ? isRu
          ? 'Переподключение к VNC-экрану VM…'
          : 'Reconnecting to guest VNC display…'
        : vmPhase === 'Ready'
          ? isRu
            ? 'Ожидание VNC-потока VM…'
            : 'Waiting for guest VNC stream…'
          : `VM ${vmPhase}`;

  ctx.fillStyle = '#d4d4d4';
  ctx.font = '13px monospace';
  ctx.fillText(
    isRu
      ? `Статус: ${vmPhase} · Режим: ${takeoverActive ? 'УПРАВЛЕНИЕ' : 'ПРОСМОТР'}`
      : `Phase: ${vmPhase} · Mode: ${takeoverActive ? 'TAKEOVER' : 'VIEW-ONLY'}`,
    18,
    68,
  );
  ctx.fillText(linkLabel, 18, 92);

  ctx.fillStyle = '#a3a3a3';
  ctx.fillText(
    isRu
      ? `Освободить управление: ${releaseChord} (без Shift / Super)`
      : `Release chord: ${releaseChord} (without Shift / Super)`,
    18,
    118,
  );
}

export function VmVncViewport({
  wsUrl,
  vmPhase,
  takeoverActive,
  releaseChord = 'Ctrl + Alt',
  testId = 'vm-vnc-canvas',
  className = 'sen-vnc-canvas',
  ariaLabel = 'Guest VM Display Viewport',
  locale,
  width = 960,
  height = 600,
  onEngageTakeover,
  onReleaseTakeover,
  onConnectionChange,
}: VmVncViewportProps) {
  const isRu =
    (locale ?? (typeof document !== 'undefined' ? document.documentElement.lang : '')).toLowerCase().startsWith('ru');
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const rfbRef = useRef<RfbClient | null>(null);
  const prevTakeoverRef = useRef(takeoverActive);
  const onConnectionChangeRef = useRef(onConnectionChange);
  onConnectionChangeRef.current = onConnectionChange;

  const [connState, setConnState] = useState<RfbConnectionState>('disconnected');

  // Manage RfbClient lifecycle against wsUrl & vmPhase
  useEffect(() => {
    const canvas = canvasRef.current;
    const trimmedUrl = wsUrl?.trim() ?? '';
    if (!canvas || !trimmedUrl || vmPhase !== 'Ready') {
      if (rfbRef.current) {
        rfbRef.current.disconnect();
        rfbRef.current = null;
      }
      setConnState('disconnected');
      onConnectionChangeRef.current?.('disconnected');
      return undefined;
    }

    const client = new RfbClient({
      canvas,
      wsUrl: trimmedUrl,
      onStateChange: (next) => {
        setConnState(next);
        onConnectionChangeRef.current?.(next);
      },
    });
    rfbRef.current = client;
    client.connect();

    return () => {
      client.disconnect();
      if (rfbRef.current === client) {
        rfbRef.current = null;
      }
    };
  }, [wsUrl, vmPhase]);

  // Flush pressed keys when takeover transitions true -> false
  useEffect(() => {
    if (prevTakeoverRef.current && !takeoverActive) {
      rfbRef.current?.releaseAllKeys();
    }
    prevTakeoverRef.current = takeoverActive;
  }, [takeoverActive]);

  // Draw monochrome fallback whenever not actively streaming frames
  useEffect(() => {
    if (connState === 'connected') return;
    const canvas = canvasRef.current;
    if (!canvas) return;
    drawMonochromeFallback(canvas, vmPhase, takeoverActive, connState, releaseChord, isRu);
  }, [connState, vmPhase, takeoverActive, releaseChord, isRu]);

  const mapPointerCoords = useCallback((clientX: number, clientY: number) => {
    const canvas = canvasRef.current;
    if (!canvas) return { x: 0, y: 0 };
    const rect = canvas.getBoundingClientRect();
    const fbW = rfbRef.current?.framebufferWidth || canvas.width || width;
    const fbH = rfbRef.current?.framebufferHeight || canvas.height || height;
    if (rect.width <= 0 || rect.height <= 0) {
      return { x: 0, y: 0 };
    }
    const relX = (clientX - rect.left) / rect.width;
    const relY = (clientY - rect.top) / rect.height;
    return {
      x: Math.max(0, Math.min(fbW - 1, Math.round(relX * fbW))),
      y: Math.max(0, Math.min(fbH - 1, Math.round(relY * fbH))),
    };
  }, [width, height]);

  const handleMouseMove = (evt: MouseEvent<HTMLCanvasElement>) => {
    if (!takeoverActive) return;
    const { x, y } = mapPointerCoords(evt.clientX, evt.clientY);
    rfbRef.current?.sendPointer(x, y, domButtonsToRfbMask(evt.buttons));
  };

  const handleMouseDown = (evt: MouseEvent<HTMLCanvasElement>) => {
    if (!takeoverActive) return;
    evt.preventDefault();
    canvasRef.current?.focus();
    const { x, y } = mapPointerCoords(evt.clientX, evt.clientY);
    rfbRef.current?.sendPointer(x, y, domButtonsToRfbMask(evt.buttons));
  };

  const handleMouseUp = (evt: MouseEvent<HTMLCanvasElement>) => {
    if (!takeoverActive) return;
    evt.preventDefault();
    const { x, y } = mapPointerCoords(evt.clientX, evt.clientY);
    rfbRef.current?.sendPointer(x, y, domButtonsToRfbMask(evt.buttons));
  };

  const handleWheel = (evt: WheelEvent<HTMLCanvasElement>) => {
    if (!takeoverActive) return;
    evt.preventDefault();
    const { x, y } = mapPointerCoords(evt.clientX, evt.clientY);
    const baseMask = domButtonsToRfbMask(evt.buttons);
    let wheelBit = 0;
    if (Math.abs(evt.deltaY) >= Math.abs(evt.deltaX)) {
      wheelBit = evt.deltaY < 0 ? 8 : evt.deltaY > 0 ? 16 : 0;
    } else {
      wheelBit = evt.deltaX < 0 ? 32 : evt.deltaX > 0 ? 64 : 0;
    }
    if (wheelBit !== 0) {
      rfbRef.current?.sendPointer(x, y, baseMask | wheelBit);
      rfbRef.current?.sendPointer(x, y, baseMask);
    }
  };

  const handleContextMenu = (evt: MouseEvent<HTMLCanvasElement>) => {
    if (takeoverActive) {
      evt.preventDefault();
    }
  };

  const handleKeyDown = (evt: KeyboardEvent<HTMLCanvasElement>) => {
    // Exact Ctrl+Alt (without Shift / Meta) releases takeover
    if (takeoverActive && evt.ctrlKey && evt.altKey && !evt.shiftKey && !evt.metaKey) {
      evt.preventDefault();
      rfbRef.current?.releaseAllKeys();
      onReleaseTakeover?.();
      return;
    }
    if (!takeoverActive) return;
    const keysym = domKeyToX11Keysym({ key: evt.key, code: evt.code });
    if (keysym !== null) {
      evt.preventDefault();
      rfbRef.current?.sendKey(keysym, true);
    }
  };

  const handleKeyUp = (evt: KeyboardEvent<HTMLCanvasElement>) => {
    if (!takeoverActive) return;
    const keysym = domKeyToX11Keysym({ key: evt.key, code: evt.code });
    if (keysym !== null) {
      evt.preventDefault();
      rfbRef.current?.sendKey(keysym, false);
    }
  };

  const handleBlur = () => {
    rfbRef.current?.releaseAllKeys();
  };

  const handleDoubleClick = () => {
    if (!takeoverActive) {
      canvasRef.current?.focus();
      onEngageTakeover?.();
    }
  };

  return (
    <canvas
      ref={canvasRef}
      width={width}
      height={height}
      tabIndex={0}
      className={className}
      aria-label={ariaLabel}
      data-testid={testId}
      data-takeover={takeoverActive ? 'true' : 'false'}
      data-vnc-state={connState}
      onMouseMove={handleMouseMove}
      onMouseDown={handleMouseDown}
      onMouseUp={handleMouseUp}
      onWheel={handleWheel}
      onContextMenu={handleContextMenu}
      onKeyDown={handleKeyDown}
      onKeyUp={handleKeyUp}
      onBlur={handleBlur}
      onDoubleClick={handleDoubleClick}
    />
  );
}
