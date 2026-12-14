/**
 * Zero-dependency synchronous RFB 3.8 WebSocket client tailored for
 * loopback `VncWsBridgeHandle` (`ws://127.0.0.1:<port>/vnc?vsock=5900`)
 * and `x11vnc -nopw -shared`.
 */

export type RfbConnectionState = 'disconnected' | 'connecting' | 'connected' | 'error';

export const RFB_ENCODING_RAW = 0;
export const RFB_ENCODING_COPYRECT = 1;
export const RFB_ENCODING_HEXTILE = 5;
export const RFB_ENCODING_DESKTOP_SIZE = -223;

export const RFB_DEFAULT_ENCODINGS: readonly number[] = [
  RFB_ENCODING_COPYRECT,
  RFB_ENCODING_HEXTILE,
  RFB_ENCODING_RAW,
  RFB_ENCODING_DESKTOP_SIZE,
];

const RECONNECT_BACKOFF_MS = [1000, 2000, 4000, 5000] as const;

const HEXTILE_RAW = 1 << 0;
const HEXTILE_BG_SPECIFIED = 1 << 1;
const HEXTILE_FG_SPECIFIED = 1 << 2;
const HEXTILE_ANY_SUBRECTS = 1 << 3;
const HEXTILE_SUBRECTS_COLOURED = 1 << 4;

const MAX_DIMENSION = 8192;

export interface ParsedRfbVersion {
  readonly major: number;
  readonly minor: number;
  readonly negotiated: '3.8' | '3.7' | '3.3';
  readonly reply: Uint8Array;
}

/**
 * Parses a 12-byte RFB server version banner (e.g. `RFB 003.008\n`) and
 * produces the negotiated client reply banner.
 */
export function parseRfbVersion(bytes: Uint8Array): ParsedRfbVersion | null {
  if (bytes.length < 12) return null;
  const text = String.fromCharCode(
    bytes[0] ?? 0,
    bytes[1] ?? 0,
    bytes[2] ?? 0,
    bytes[3] ?? 0,
    bytes[4] ?? 0,
    bytes[5] ?? 0,
    bytes[6] ?? 0,
    bytes[7] ?? 0,
    bytes[8] ?? 0,
    bytes[9] ?? 0,
    bytes[10] ?? 0,
    bytes[11] ?? 0,
  );
  const match = /^RFB (\d{3})\.(\d{3})\n$/.exec(text);
  if (!match) return null;
  const major = Number.parseInt(match[1] ?? '0', 10);
  const minor = Number.parseInt(match[2] ?? '0', 10);
  if (major < 3) return null;

  let negotiated: '3.8' | '3.7' | '3.3';
  let replyStr: string;
  if (major > 3 || minor >= 8) {
    negotiated = '3.8';
    replyStr = 'RFB 003.008\n';
  } else if (minor >= 7) {
    negotiated = '3.7';
    replyStr = 'RFB 003.007\n';
  } else {
    negotiated = '3.3';
    replyStr = 'RFB 003.003\n';
  }

  const reply = new Uint8Array(12);
  for (let i = 0; i < 12; i += 1) {
    reply[i] = replyStr.charCodeAt(i);
  }
  return { major, minor, negotiated, reply };
}

/**
 * Builds RFB `SetPixelFormat` (message type 0) for 32bpp RGBX little-endian:
 * `rShift=0, gShift=8, bShift=16`, `rMax=255, gMax=255, bMax=255`.
 * Matches HTML5 Canvas `ImageData` byte order `[R, G, B, A]`.
 */
export function buildSetPixelFormatRgbxLe(): Uint8Array {
  const buf = new Uint8Array(20);
  const view = new DataView(buf.buffer);
  buf[0] = 0; // SetPixelFormat
  // bytes 1..3: padding
  buf[4] = 32; // bits-per-pixel
  buf[5] = 24; // depth
  buf[6] = 0; // big-endian-flag (LE)
  buf[7] = 1; // true-colour-flag
  view.setUint16(8, 255, false); // red-max
  view.setUint16(10, 255, false); // green-max
  view.setUint16(12, 255, false); // blue-max
  buf[14] = 0; // red-shift
  buf[15] = 8; // green-shift
  buf[16] = 16; // blue-shift
  // bytes 17..19: padding
  return buf;
}

/**
 * Builds RFB `SetEncodings` (message type 2).
 */
export function buildSetEncodings(
  encodings: readonly number[] = RFB_DEFAULT_ENCODINGS,
): Uint8Array {
  const buf = new Uint8Array(4 + encodings.length * 4);
  const view = new DataView(buf.buffer);
  buf[0] = 2; // SetEncodings
  buf[1] = 0; // padding
  view.setUint16(2, encodings.length, false);
  for (let i = 0; i < encodings.length; i += 1) {
    view.setInt32(4 + i * 4, encodings[i] ?? 0, false);
  }
  return buf;
}

/**
 * Builds RFB `FramebufferUpdateRequest` (message type 3).
 */
export function buildFramebufferUpdateRequest(
  incremental: boolean,
  x: number,
  y: number,
  width: number,
  height: number,
): Uint8Array {
  const buf = new Uint8Array(10);
  const view = new DataView(buf.buffer);
  buf[0] = 3; // FramebufferUpdateRequest
  buf[1] = incremental ? 1 : 0;
  view.setUint16(2, Math.max(0, Math.min(0xffff, x | 0)), false);
  view.setUint16(4, Math.max(0, Math.min(0xffff, y | 0)), false);
  view.setUint16(6, Math.max(0, Math.min(0xffff, width | 0)), false);
  view.setUint16(8, Math.max(0, Math.min(0xffff, height | 0)), false);
  return buf;
}

/**
 * Builds RFB `KeyEvent` (message type 4).
 */
export function buildKeyEvent(keysym: number, down: boolean): Uint8Array {
  const buf = new Uint8Array(8);
  const view = new DataView(buf.buffer);
  buf[0] = 4; // KeyEvent
  buf[1] = down ? 1 : 0;
  // bytes 2..3: padding
  view.setUint32(4, keysym >>> 0, false);
  return buf;
}

/**
 * Builds RFB `PointerEvent` (message type 5).
 */
export function buildPointerEvent(x: number, y: number, buttonMask: number): Uint8Array {
  const buf = new Uint8Array(6);
  const view = new DataView(buf.buffer);
  buf[0] = 5; // PointerEvent
  buf[1] = buttonMask & 0xff;
  view.setUint16(2, Math.max(0, Math.min(0xffff, Math.round(x))), false);
  view.setUint16(4, Math.max(0, Math.min(0xffff, Math.round(y))), false);
  return buf;
}

/**
 * Decodes a 32bpp RGBX LE Raw rectangle into an RGBA `Uint8ClampedArray`
 * (setting every pixel's alpha channel to 255).
 */
export function decodeRawRectRgbxToRgba(
  src: Uint8Array,
  offset: number,
  width: number,
  height: number,
  dst?: Uint8ClampedArray,
): Uint8ClampedArray {
  const byteLen = width * height * 4;
  const out = dst && dst.length >= byteLen ? dst : new Uint8ClampedArray(byteLen);
  for (let i = 0; i < byteLen; i += 4) {
    out[i] = src[offset + i] ?? 0;
    out[i + 1] = src[offset + i + 1] ?? 0;
    out[i + 2] = src[offset + i + 2] ?? 0;
    out[i + 3] = 255;
  }
  return out;
}

/**
 * Decodes the 4-byte CopyRect payload (`srcX`, `srcY` big-endian u16).
 */
export function decodeCopyRectParams(
  src: Uint8Array,
  offset: number,
): { readonly srcX: number; readonly srcY: number } {
  const view = new DataView(src.buffer, src.byteOffset + offset, 4);
  return {
    srcX: view.getUint16(0, false),
    srcY: view.getUint16(2, false),
  };
}

const SPECIAL_KEY_MAP: Readonly<Record<string, number>> = {
  Backspace: 0xff08,
  Tab: 0xff09,
  Enter: 0xff0d,
  Pause: 0xff13,
  ScrollLock: 0xff14,
  Escape: 0xff1b,
  Delete: 0xffff,
  Home: 0xff50,
  ArrowLeft: 0xff51,
  ArrowUp: 0xff52,
  ArrowRight: 0xff53,
  ArrowDown: 0xff54,
  PageUp: 0xff55,
  PageDown: 0xff56,
  End: 0xff57,
  PrintScreen: 0xff61,
  Insert: 0xff63,
  ContextMenu: 0xff67,
  NumLock: 0xff7f,
  F1: 0xffbe,
  F2: 0xffbf,
  F3: 0xffc0,
  F4: 0xffc1,
  F5: 0xffc2,
  F6: 0xffc3,
  F7: 0xffc4,
  F8: 0xffc5,
  F9: 0xffc6,
  F10: 0xffc7,
  F11: 0xffc8,
  F12: 0xffc9,
  Shift: 0xffe1,
  Control: 0xffe3,
  CapsLock: 0xffe5,
  Meta: 0xffe7,
  Alt: 0xffe9,
  AltGraph: 0xffea,
};

/**
 * Maps a DOM `KeyboardEvent`-like `{ key, code }` to an X11 keysym:
 * - Named special keys & left/right modifiers
 * - Printable ASCII (`0x20..=0x7e`) and Latin-1 (`0xa0..=0xff`) 1:1
 * - Non-Latin Unicode (Cyrillic, Greek, etc.) as `0x01000000 | codePoint`
 */
export function domKeyToX11Keysym(evt: { readonly key: string; readonly code?: string }): number | null {
  const { key, code } = evt;
  if (!key || key === 'Unidentified' || key === 'Dead' || key === 'Process') {
    return null;
  }

  // Disambiguate left/right modifier keys when `code` is provided
  if (key === 'Shift') return code === 'ShiftRight' ? 0xffe2 : 0xffe1;
  if (key === 'Control') return code === 'ControlRight' ? 0xffe4 : 0xffe3;
  if (key === 'Alt') return code === 'AltRight' ? 0xffea : 0xffe9;
  if (key === 'Meta') return code === 'MetaRight' ? 0xffe8 : 0xffe7;

  const special = SPECIAL_KEY_MAP[key];
  if (special !== undefined) {
    return special;
  }

  // Single Unicode code point (handles surrogate pairs too via Array.from)
  const chars = Array.from(key);
  if (chars.length === 1) {
    const cp = chars[0]?.codePointAt(0);
    if (cp === undefined) return null;
    if (cp >= 0x20 && cp <= 0x7e) return cp;
    if (cp >= 0xa0 && cp <= 0xff) return cp;
    if (cp > 0xff && cp <= 0x10ffff) return 0x01000000 | cp;
  }

  return null;
}

class ByteQueue {
  private buf = new Uint8Array(65536);
  private head = 0;
  private tail = 0;

  public get length(): number {
    return this.tail - this.head;
  }

  public clear(): void {
    this.head = 0;
    this.tail = 0;
  }

  public push(chunk: Uint8Array): void {
    if (chunk.length === 0) return;
    const needed = this.length + chunk.length;
    if (this.tail + chunk.length > this.buf.length) {
      if (needed <= this.buf.length) {
        this.buf.copyWithin(0, this.head, this.tail);
        this.tail -= this.head;
        this.head = 0;
      } else {
        let nextCap = this.buf.length;
        while (nextCap < needed) {
          nextCap *= 2;
        }
        const next = new Uint8Array(nextCap);
        next.set(this.buf.subarray(this.head, this.tail), 0);
        this.buf = next;
        this.tail -= this.head;
        this.head = 0;
      }
    }
    this.buf.set(chunk, this.tail);
    this.tail += chunk.length;
  }

  public peekByte(offset = 0): number {
    return this.buf[this.head + offset] ?? 0;
  }

  public peekUint16BE(offset: number): number {
    const i = this.head + offset;
    return (((this.buf[i] ?? 0) << 8) | (this.buf[i + 1] ?? 0)) >>> 0;
  }

  public peekUint32BE(offset: number): number {
    const i = this.head + offset;
    return (
      (((this.buf[i] ?? 0) << 24) |
        ((this.buf[i + 1] ?? 0) << 16) |
        ((this.buf[i + 2] ?? 0) << 8) |
        (this.buf[i + 3] ?? 0)) >>>
      0
    );
  }

  public peekInt32BE(offset: number): number {
    return this.peekUint32BE(offset) | 0;
  }

  public viewRaw(offset: number): Uint8Array {
    return this.buf.subarray(this.head + offset, this.tail);
  }

  public consume(n: number): void {
    this.head += n;
    if (this.head >= this.tail) {
      this.head = 0;
      this.tail = 0;
    }
  }
}

type HandshakePhase =
  | 'version'
  | 'sec_types'
  | 'sec_type_33'
  | 'sec_result'
  | 'server_init'
  | 'normal';

interface ActiveRect {
  readonly x: number;
  readonly y: number;
  readonly w: number;
  readonly h: number;
  readonly encoding: number;
}

interface HextileState {
  tx: number;
  ty: number;
  bg: [number, number, number];
  fg: [number, number, number];
  imageData: ImageData | null;
}

export interface RfbClientOptions {
  readonly canvas: HTMLCanvasElement;
  readonly wsUrl: string;
  readonly onStateChange?: (state: RfbConnectionState, detail?: string) => void;
  readonly onFramebufferSize?: (width: number, height: number) => void;
}

export class RfbClient {
  private readonly canvas: HTMLCanvasElement;
  private readonly wsUrl: string;
  private readonly onStateChange?: (state: RfbConnectionState, detail?: string) => void;
  private readonly onFramebufferSize?: (width: number, height: number) => void;

  private ws: WebSocket | null = null;
  private disposed = false;
  private state: RfbConnectionState = 'disconnected';
  private backoffIndex = 0;
  private reconnectTimer: ReturnType<typeof setTimeout> | null = null;

  private readonly queue = new ByteQueue();
  private phase: HandshakePhase = 'version';
  private proto: '3.8' | '3.7' | '3.3' = '3.8';

  private fbWidth = 0;
  private fbHeight = 0;
  private needsFullUpdate = false;

  // Normal-mode framing state
  private rectsRemaining = 0;
  private currentRect: ActiveRect | null = null;
  private hextile: HextileState | null = null;

  // Input state tracking for clean releaseAllKeys()
  private readonly pressedKeys = new Set<number>();
  private lastPointerX = 0;
  private lastPointerY = 0;
  private lastButtonMask = 0;

  public constructor(options: RfbClientOptions) {
    this.canvas = options.canvas;
    this.wsUrl = options.wsUrl;
    this.onStateChange = options.onStateChange;
    this.onFramebufferSize = options.onFramebufferSize;
  }

  public get connectionState(): RfbConnectionState {
    return this.state;
  }

  public get framebufferWidth(): number {
    return this.fbWidth || this.canvas.width || 1440;
  }

  public get framebufferHeight(): number {
    return this.fbHeight || this.canvas.height || 900;
  }

  public connect(): void {
    if (this.disposed) return;
    if (!this.wsUrl || this.wsUrl.trim() === '' || typeof WebSocket === 'undefined') {
      this.setState('disconnected');
      return;
    }
    this.clearReconnectTimer();
    this.closeSocketOnly();
    this.resetParser();
    this.setState('connecting');

    let ws: WebSocket;
    try {
      ws = new WebSocket(this.wsUrl);
    } catch (err) {
      this.setState('error', err instanceof Error ? err.message : String(err));
      this.scheduleReconnect();
      return;
    }
    ws.binaryType = 'arraybuffer';
    this.ws = ws;

    ws.onopen = () => {
      if (this.disposed || this.ws !== ws) return;
      this.setState('connecting');
    };

    ws.onmessage = (event: MessageEvent) => {
      if (this.disposed || this.ws !== ws) return;
      if (event.data instanceof ArrayBuffer) {
        this.queue.push(new Uint8Array(event.data));
        this.drain();
      } else if (typeof Blob !== 'undefined' && event.data instanceof Blob) {
        void event.data.arrayBuffer().then((ab) => {
          if (this.disposed || this.ws !== ws) return;
          this.queue.push(new Uint8Array(ab));
          this.drain();
        });
      }
    };

    ws.onerror = () => {
      if (this.disposed || this.ws !== ws) return;
      this.setState('error', 'VNC WebSocket connection error');
    };

    ws.onclose = () => {
      if (this.ws === ws) {
        this.ws = null;
      }
      if (this.disposed) return;
      this.pressedKeys.clear();
      this.lastButtonMask = 0;
      this.setState('disconnected');
      this.scheduleReconnect();
    };
  }

  public disconnect(): void {
    this.disposed = true;
    this.clearReconnectTimer();
    this.releaseAllKeys();
    this.closeSocketOnly();
    this.queue.clear();
    this.setState('disconnected');
  }

  public sendPointer(x: number, y: number, buttonMask: number): void {
    if (this.state !== 'connected' || !this.ws || this.ws.readyState !== WebSocket.OPEN) {
      return;
    }
    const maxX = Math.max(0, this.framebufferWidth - 1);
    const maxY = Math.max(0, this.framebufferHeight - 1);
    const clampedX = Math.max(0, Math.min(maxX, Math.round(x)));
    const clampedY = Math.max(0, Math.min(maxY, Math.round(y)));
    this.lastPointerX = clampedX;
    this.lastPointerY = clampedY;
    this.lastButtonMask = buttonMask & 0xff;
    this.sendRaw(buildPointerEvent(clampedX, clampedY, this.lastButtonMask));
  }

  public sendKey(keysym: number, down: boolean): void {
    if (this.state !== 'connected' || !this.ws || this.ws.readyState !== WebSocket.OPEN) {
      return;
    }
    const ks = keysym >>> 0;
    if (down) {
      this.pressedKeys.add(ks);
    } else {
      this.pressedKeys.delete(ks);
    }
    this.sendRaw(buildKeyEvent(ks, down));
  }

  public releaseAllKeys(): void {
    if (this.ws && this.ws.readyState === WebSocket.OPEN && this.state === 'connected') {
      for (const ks of Array.from(this.pressedKeys)) {
        this.sendRaw(buildKeyEvent(ks, false));
      }
      if (this.lastButtonMask !== 0) {
        this.sendRaw(buildPointerEvent(this.lastPointerX, this.lastPointerY, 0));
      }
    }
    this.pressedKeys.clear();
    this.lastButtonMask = 0;
  }

  private setState(next: RfbConnectionState, detail?: string): void {
    if (this.state === next && detail === undefined) return;
    this.state = next;
    this.onStateChange?.(next, detail);
  }

  private resetParser(): void {
    this.queue.clear();
    this.phase = 'version';
    this.proto = '3.8';
    this.rectsRemaining = 0;
    this.currentRect = null;
    this.hextile = null;
    this.needsFullUpdate = false;
  }

  private clearReconnectTimer(): void {
    if (this.reconnectTimer !== null) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
  }

  private scheduleReconnect(): void {
    if (this.disposed) return;
    this.clearReconnectTimer();
    const delay =
      RECONNECT_BACKOFF_MS[Math.min(this.backoffIndex, RECONNECT_BACKOFF_MS.length - 1)] ?? 5000;
    this.backoffIndex = Math.min(this.backoffIndex + 1, RECONNECT_BACKOFF_MS.length - 1);
    this.reconnectTimer = setTimeout(() => {
      this.reconnectTimer = null;
      if (!this.disposed) {
        this.connect();
      }
    }, delay);
  }

  private closeSocketOnly(): void {
    const ws = this.ws;
    this.ws = null;
    if (!ws) return;
    ws.onopen = null;
    ws.onmessage = null;
    ws.onerror = null;
    ws.onclose = null;
    try {
      ws.close();
    } catch {
      // ignore close errors
    }
  }

  private sendRaw(bytes: Uint8Array): void {
    if (!this.ws || this.ws.readyState !== WebSocket.OPEN) return;
    try {
      this.ws.send(bytes);
    } catch {
      // socket will trigger onerror/onclose
    }
  }

  private failProtocol(reason: string): void {
    this.setState('error', reason);
    this.closeSocketOnly();
    this.scheduleReconnect();
  }

  private drain(): void {
    try {
      while (!this.disposed && this.ws) {
        if (this.phase !== 'normal') {
          if (!this.stepHandshake()) return;
        } else if (!this.stepNormal()) {
          return;
        }
      }
    } catch (err) {
      this.failProtocol(err instanceof Error ? err.message : String(err));
    }
  }

  private stepHandshake(): boolean {
    switch (this.phase) {
      case 'version': {
        if (this.queue.length < 12) return false;
        const parsed = parseRfbVersion(this.queue.viewRaw(0));
        if (!parsed) {
          this.failProtocol('Invalid RFB server protocol version banner');
          return false;
        }
        this.queue.consume(12);
        this.proto = parsed.negotiated;
        this.sendRaw(parsed.reply);
        this.phase = this.proto === '3.3' ? 'sec_type_33' : 'sec_types';
        return true;
      }

      case 'sec_types': {
        if (this.queue.length < 1) return false;
        const count = this.queue.peekByte(0);
        if (count === 0) {
          if (this.queue.length < 5) return false;
          const reasonLen = this.queue.peekUint32BE(1);
          if (this.queue.length < 5 + reasonLen) return false;
          this.queue.consume(5 + reasonLen);
          this.failProtocol('VNC server rejected connection during security negotiation');
          return false;
        }
        if (this.queue.length < 1 + count) return false;
        let hasNone = false;
        for (let i = 0; i < count; i += 1) {
          if (this.queue.peekByte(1 + i) === 1) {
            hasNone = true;
            break;
          }
        }
        this.queue.consume(1 + count);
        if (!hasNone) {
          this.failProtocol('VNC server does not offer SecurityType None (1)');
          return false;
        }
        this.sendRaw(new Uint8Array([1]));
        if (this.proto === '3.8') {
          this.phase = 'sec_result';
        } else {
          // RFB 3.7 with SecurityType None skips SecurityResult
          this.sendRaw(new Uint8Array([1])); // ClientInit(sharedFlag=1)
          this.phase = 'server_init';
        }
        return true;
      }

      case 'sec_type_33': {
        if (this.queue.length < 4) return false;
        const secType = this.queue.peekUint32BE(0);
        if (secType === 0) {
          if (this.queue.length < 8) return false;
          const reasonLen = this.queue.peekUint32BE(4);
          if (this.queue.length < 8 + reasonLen) return false;
          this.queue.consume(8 + reasonLen);
          this.failProtocol('VNC 3.3 server rejected connection');
          return false;
        }
        this.queue.consume(4);
        if (secType !== 1) {
          this.failProtocol(`Unsupported RFB 3.3 security type: ${secType}`);
          return false;
        }
        this.sendRaw(new Uint8Array([1])); // ClientInit(sharedFlag=1)
        this.phase = 'server_init';
        return true;
      }

      case 'sec_result': {
        if (this.queue.length < 4) return false;
        const result = this.queue.peekUint32BE(0);
        if (result !== 0) {
          if (this.queue.length >= 8) {
            const reasonLen = this.queue.peekUint32BE(4);
            if (this.queue.length < 8 + reasonLen) return false;
            this.queue.consume(8 + reasonLen);
          } else {
            this.queue.consume(4);
          }
          this.failProtocol(`VNC SecurityResult failed (${result})`);
          return false;
        }
        this.queue.consume(4);
        this.sendRaw(new Uint8Array([1])); // ClientInit(sharedFlag=1)
        this.phase = 'server_init';
        return true;
      }

      case 'server_init': {
        if (this.queue.length < 24) return false;
        const nameLen = this.queue.peekUint32BE(20);
        if (this.queue.length < 24 + nameLen) return false;
        const width = this.queue.peekUint16BE(0);
        const height = this.queue.peekUint16BE(2);
        this.queue.consume(24 + nameLen);

        this.applyFramebufferSize(width, height);
        this.phase = 'normal';
        this.backoffIndex = 0;
        this.setState('connected');

        this.sendRaw(buildSetPixelFormatRgbxLe());
        this.sendRaw(buildSetEncodings(RFB_DEFAULT_ENCODINGS));
        this.sendRaw(buildFramebufferUpdateRequest(false, 0, 0, this.fbWidth, this.fbHeight));
        return true;
      }

      case 'normal':
        return false;
    }
  }

  private applyFramebufferSize(width: number, height: number): void {
    const w = Math.max(1, Math.min(MAX_DIMENSION, width));
    const h = Math.max(1, Math.min(MAX_DIMENSION, height));
    this.fbWidth = w;
    this.fbHeight = h;
    if (this.canvas.width !== w) {
      this.canvas.width = w;
    }
    if (this.canvas.height !== h) {
      this.canvas.height = h;
    }
    this.onFramebufferSize?.(w, h);
  }

  private get2dContext(): CanvasRenderingContext2D | null {
    try {
      return this.canvas.getContext('2d');
    } catch {
      return null;
    }
  }

  private stepNormal(): boolean {
    if (this.rectsRemaining > 0) {
      return this.stepFramebufferRect();
    }

    if (this.queue.length < 1) return false;
    const msgType = this.queue.peekByte(0);

    switch (msgType) {
      case 0: {
        // FramebufferUpdate
        if (this.queue.length < 4) return false;
        const numRects = this.queue.peekUint16BE(2);
        this.queue.consume(4);
        if (numRects === 0) {
          this.requestNextFrame();
          return true;
        }
        this.rectsRemaining = numRects;
        this.currentRect = null;
        this.hextile = null;
        return true;
      }

      case 1: {
        // SetColourMapEntries
        if (this.queue.length < 6) return false;
        const numColours = this.queue.peekUint16BE(4);
        const total = 6 + numColours * 6;
        if (this.queue.length < total) return false;
        this.queue.consume(total);
        return true;
      }

      case 2: {
        // Bell
        this.queue.consume(1);
        return true;
      }

      case 3: {
        // ServerCutText
        if (this.queue.length < 8) return false;
        const len = this.queue.peekUint32BE(4);
        const total = 8 + len;
        if (this.queue.length < total) return false;
        this.queue.consume(total);
        return true;
      }

      default:
        this.failProtocol(`Unsupported RFB server message type: ${msgType}`);
        return false;
    }
  }

  private stepFramebufferRect(): boolean {
    if (!this.currentRect) {
      if (this.queue.length < 12) return false;
      const x = this.queue.peekUint16BE(0);
      const y = this.queue.peekUint16BE(2);
      const w = this.queue.peekUint16BE(4);
      const h = this.queue.peekUint16BE(6);
      const encoding = this.queue.peekInt32BE(8);
      this.queue.consume(12);
      this.currentRect = { x, y, w, h, encoding };
    }

    const rect = this.currentRect;
    switch (rect.encoding) {
      case RFB_ENCODING_DESKTOP_SIZE: {
        this.applyFramebufferSize(rect.w, rect.h);
        this.needsFullUpdate = true;
        this.finishCurrentRect();
        return true;
      }

      case RFB_ENCODING_RAW: {
        const byteLen = rect.w * rect.h * 4;
        if (this.queue.length < byteLen) return false;
        if (rect.w > 0 && rect.h > 0) {
          const ctx = this.get2dContext();
          if (ctx) {
            const img = ctx.createImageData(rect.w, rect.h);
            decodeRawRectRgbxToRgba(this.queue.viewRaw(0), 0, rect.w, rect.h, img.data);
            ctx.putImageData(img, rect.x, rect.y);
          }
        }
        this.queue.consume(byteLen);
        this.finishCurrentRect();
        return true;
      }

      case RFB_ENCODING_COPYRECT: {
        if (this.queue.length < 4) return false;
        const { srcX, srcY } = decodeCopyRectParams(this.queue.viewRaw(0), 0);
        this.queue.consume(4);
        if (rect.w > 0 && rect.h > 0) {
          const ctx = this.get2dContext();
          if (ctx) {
            if (typeof ctx.drawImage === 'function') {
              ctx.drawImage(
                this.canvas,
                srcX,
                srcY,
                rect.w,
                rect.h,
                rect.x,
                rect.y,
                rect.w,
                rect.h,
              );
            } else if (typeof ctx.getImageData === 'function') {
              const img = ctx.getImageData(srcX, srcY, rect.w, rect.h);
              ctx.putImageData(img, rect.x, rect.y);
            }
          }
        }
        this.finishCurrentRect();
        return true;
      }

      case RFB_ENCODING_HEXTILE: {
        return this.stepHextileRect(rect);
      }

      default:
        this.failProtocol(`Unsupported RFB rectangle encoding: ${rect.encoding}`);
        return false;
    }
  }

  private stepHextileRect(rect: ActiveRect): boolean {
    if (rect.w === 0 || rect.h === 0) {
      this.finishCurrentRect();
      return true;
    }

    if (!this.hextile) {
      const ctx = this.get2dContext();
      const imageData = ctx ? ctx.createImageData(rect.w, rect.h) : null;
      this.hextile = {
        tx: 0,
        ty: 0,
        bg: [0, 0, 0],
        fg: [255, 255, 255],
        imageData,
      };
    }

    const st = this.hextile;

    while (st.ty < rect.h) {
      const th = Math.min(16, rect.h - st.ty);
      while (st.tx < rect.w) {
        const tw = Math.min(16, rect.w - st.tx);
        if (this.queue.length < 1) return false;
        const subencoding = this.queue.peekByte(0);

        if ((subencoding & HEXTILE_RAW) !== 0) {
          const needed = 1 + tw * th * 4;
          if (this.queue.length < needed) return false;
          if (st.imageData) {
            const raw = this.queue.viewRaw(1);
            const data = st.imageData.data;
            let srcOff = 0;
            for (let row = 0; row < th; row += 1) {
              let dstOff = ((st.ty + row) * rect.w + st.tx) * 4;
              for (let col = 0; col < tw; col += 1) {
                data[dstOff] = raw[srcOff] ?? 0;
                data[dstOff + 1] = raw[srcOff + 1] ?? 0;
                data[dstOff + 2] = raw[srcOff + 2] ?? 0;
                data[dstOff + 3] = 255;
                srcOff += 4;
                dstOff += 4;
              }
            }
          }
          this.queue.consume(needed);
        } else {
          // Compute exact tile byte length before consuming
          let off = 1;
          const hasBg = (subencoding & HEXTILE_BG_SPECIFIED) !== 0;
          const hasFg = (subencoding & HEXTILE_FG_SPECIFIED) !== 0;
          const hasSubrects = (subencoding & HEXTILE_ANY_SUBRECTS) !== 0;
          const subrectsColoured = (subencoding & HEXTILE_SUBRECTS_COLOURED) !== 0;

          if (hasBg) off += 4;
          if (hasFg) off += 4;
          if (hasSubrects) {
            if (this.queue.length < off + 1) return false;
            const numSubrects = this.queue.peekByte(off);
            off += 1;
            const perSubrect = subrectsColoured ? 6 : 2;
            const totalNeeded = off + numSubrects * perSubrect;
            if (this.queue.length < totalNeeded) return false;
          } else if (this.queue.length < off) {
            return false;
          }

          // Now all bytes for this tile are guaranteed to be available
          let cursor = 1;
          if (hasBg) {
            st.bg = [
              this.queue.peekByte(cursor),
              this.queue.peekByte(cursor + 1),
              this.queue.peekByte(cursor + 2),
            ];
            cursor += 4;
          }
          if (st.imageData) {
            fillRectRgba(st.imageData.data, rect.w, st.tx, st.ty, tw, th, st.bg[0], st.bg[1], st.bg[2]);
          }
          if (hasFg) {
            st.fg = [
              this.queue.peekByte(cursor),
              this.queue.peekByte(cursor + 1),
              this.queue.peekByte(cursor + 2),
            ];
            cursor += 4;
          }
          if (hasSubrects) {
            const numSubrects = this.queue.peekByte(cursor);
            cursor += 1;
            for (let s = 0; s < numSubrects; s += 1) {
              let r = st.fg[0];
              let g = st.fg[1];
              let b = st.fg[2];
              if (subrectsColoured) {
                r = this.queue.peekByte(cursor);
                g = this.queue.peekByte(cursor + 1);
                b = this.queue.peekByte(cursor + 2);
                cursor += 4;
              }
              const xy = this.queue.peekByte(cursor);
              const wh = this.queue.peekByte(cursor + 1);
              cursor += 2;
              const sx = (xy >> 4) & 0x0f;
              const sy = xy & 0x0f;
              const sw = ((wh >> 4) & 0x0f) + 1;
              const sh = (wh & 0x0f) + 1;
              if (st.imageData) {
                fillRectRgba(
                  st.imageData.data,
                  rect.w,
                  st.tx + sx,
                  st.ty + sy,
                  Math.min(sw, rect.w - (st.tx + sx)),
                  Math.min(sh, rect.h - (st.ty + sy)),
                  r,
                  g,
                  b,
                );
              }
            }
          }
          this.queue.consume(cursor);
        }

        st.tx += 16;
      }
      st.tx = 0;
      st.ty += 16;
    }

    if (st.imageData) {
      const ctx = this.get2dContext();
      if (ctx) {
        ctx.putImageData(st.imageData, rect.x, rect.y);
      }
    }
    this.hextile = null;
    this.finishCurrentRect();
    return true;
  }

  private finishCurrentRect(): void {
    this.currentRect = null;
    this.hextile = null;
    this.rectsRemaining = Math.max(0, this.rectsRemaining - 1);
    if (this.rectsRemaining === 0) {
      this.requestNextFrame();
    }
  }

  private requestNextFrame(): void {
    const incremental = !this.needsFullUpdate;
    this.needsFullUpdate = false;
    this.sendRaw(
      buildFramebufferUpdateRequest(incremental, 0, 0, this.fbWidth, this.fbHeight),
    );
  }
}

function fillRectRgba(
  data: Uint8ClampedArray,
  stridePx: number,
  x: number,
  y: number,
  w: number,
  h: number,
  r: number,
  g: number,
  b: number,
): void {
  for (let row = 0; row < h; row += 1) {
    let off = ((y + row) * stridePx + x) * 4;
    for (let col = 0; col < w; col += 1) {
      data[off] = r;
      data[off + 1] = g;
      data[off + 2] = b;
      data[off + 3] = 255;
      off += 4;
    }
  }
}
