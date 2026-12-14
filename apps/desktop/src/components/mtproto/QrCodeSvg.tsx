import { useMemo } from 'react';

export interface QrCodeSvgProps {
  readonly value: string;
  readonly size?: number;
  readonly label?: string;
  readonly className?: string;
  readonly 'data-testid'?: string;
}

interface QrVersionSpec {
  readonly version: number;
  readonly size: number;
  readonly totalCodewords: number;
  readonly dataCodewords: number;
  readonly ecCodewords: number;
  readonly alignCenters: readonly number[];
}

const QR_SPECS: readonly QrVersionSpec[] = [
  { version: 1, size: 21, totalCodewords: 26, dataCodewords: 19, ecCodewords: 7, alignCenters: [] },
  { version: 2, size: 25, totalCodewords: 44, dataCodewords: 34, ecCodewords: 10, alignCenters: [6, 18] },
  { version: 3, size: 29, totalCodewords: 70, dataCodewords: 55, ecCodewords: 15, alignCenters: [6, 22] },
  { version: 4, size: 33, totalCodewords: 100, dataCodewords: 80, ecCodewords: 20, alignCenters: [6, 26] },
  { version: 5, size: 37, totalCodewords: 134, dataCodewords: 108, ecCodewords: 26, alignCenters: [6, 30] },
];

const GF_EXP = new Uint8Array(512);
const GF_LOG = new Uint8Array(256);

(() => {
  let x = 1;
  for (let i = 0; i < 255; i += 1) {
    GF_EXP[i] = x;
    GF_LOG[x] = i;
    x <<= 1;
    if (x & 0x100) {
      x ^= 0x11d;
    }
  }
  for (let i = 255; i < 512; i += 1) {
    GF_EXP[i] = GF_EXP[i - 255] ?? 0;
  }
})();

function gfMul(a: number, b: number): number {
  if (a === 0 || b === 0) return 0;
  return GF_EXP[(GF_LOG[a] ?? 0) + (GF_LOG[b] ?? 0)] ?? 0;
}

function computeEcCodewords(data: readonly number[], ecCount: number): number[] {
  let gen = [1];
  for (let i = 0; i < ecCount; i += 1) {
    const next = new Array<number>(gen.length + 1).fill(0);
    const factor = GF_EXP[i] ?? 1;
    for (let j = 0; j < gen.length; j += 1) {
      next[j] = (next[j] ?? 0) ^ (gen[j] ?? 0);
      next[j + 1] = (next[j + 1] ?? 0) ^ gfMul(gen[j] ?? 0, factor);
    }
    gen = next;
  }

  const msg = new Array<number>(data.length + ecCount).fill(0);
  for (let i = 0; i < data.length; i += 1) {
    msg[i] = data[i] ?? 0;
  }
  for (let i = 0; i < data.length; i += 1) {
    const coef = msg[i] ?? 0;
    if (coef !== 0) {
      for (let j = 0; j < gen.length; j += 1) {
        msg[i + j] = (msg[i + j] ?? 0) ^ gfMul(gen[j] ?? 0, coef);
      }
    }
  }
  return msg.slice(data.length);
}

function encodeFormatInfo(maskId: number): number {
  // EC Level L = 0b01
  const data = (0b01 << 3) | (maskId & 0b111);
  let rem = data << 10;
  for (let i = 14; i >= 10; i -= 1) {
    if ((rem >> i) & 1) {
      rem ^= 0x537 << (i - 10);
    }
  }
  return ((data << 10) | rem) ^ 0x5412;
}

const FALLBACK_SPEC: QrVersionSpec = {
  version: 5,
  size: 37,
  totalCodewords: 134,
  dataCodewords: 108,
  ecCodewords: 26,
  alignCenters: [6, 30],
};

function buildQrMatrix(text: string): boolean[][] {
  const bytes = Array.from(new TextEncoder().encode(text)).slice(0, 106);
  const spec =
    QR_SPECS.find((s) => bytes.length + 2 <= s.dataCodewords) ?? FALLBACK_SPEC;

  const bits: number[] = [];
  const pushBits = (val: number, count: number) => {
    for (let i = count - 1; i >= 0; i -= 1) {
      bits.push((val >> i) & 1);
    }
  };

  // Byte mode indicator (0100) + 8-bit character count
  pushBits(0b0100, 4);
  pushBits(bytes.length, 8);
  for (const b of bytes) {
    pushBits(b, 8);
  }

  const maxBits = spec.dataCodewords * 8;
  const terminatorLen = Math.min(4, maxBits - bits.length);
  pushBits(0, terminatorLen);
  while (bits.length % 8 !== 0) {
    bits.push(0);
  }

  const dataCodewords: number[] = [];
  for (let i = 0; i < bits.length; i += 8) {
    let byte = 0;
    for (let j = 0; j < 8; j += 1) {
      byte = (byte << 1) | (bits[i + j] ?? 0);
    }
    dataCodewords.push(byte);
  }

  let padToggle = true;
  while (dataCodewords.length < spec.dataCodewords) {
    dataCodewords.push(padToggle ? 0xec : 0x11);
    padToggle = !padToggle;
  }

  const ecCodewords = computeEcCodewords(dataCodewords, spec.ecCodewords);
  const allCodewords = [...dataCodewords, ...ecCodewords];
  const allBits: number[] = [];
  for (const cw of allCodewords) {
    for (let i = 7; i >= 0; i -= 1) {
      allBits.push((cw >> i) & 1);
    }
  }

  const n = spec.size;
  const modules: (boolean | null)[][] = Array.from({ length: n }, () =>
    Array.from({ length: n }, () => null),
  );
  const isReserved: boolean[][] = Array.from({ length: n }, () =>
    Array.from({ length: n }, () => false),
  );

  const setModule = (r: number, c: number, dark: boolean, reserve = true) => {
    if (r < 0 || r >= n || c < 0 || c >= n) return;
    const row = modules[r];
    const resRow = isReserved[r];
    if (row) row[c] = dark;
    if (reserve && resRow) resRow[c] = true;
  };

  const placeFinder = (top: number, left: number) => {
    for (let dr = -1; dr <= 7; dr += 1) {
      for (let dc = -1; dc <= 7; dc += 1) {
        const r = top + dr;
        const c = left + dc;
        if (r < 0 || r >= n || c < 0 || c >= n) continue;
        const inOuter = dr === 0 || dr === 6 || dc === 0 || dc === 6;
        const inInner = dr >= 2 && dr <= 4 && dc >= 2 && dc <= 4;
        const inSeparator = dr === -1 || dr === 7 || dc === -1 || dc === 7;
        setModule(r, c, !inSeparator && (inOuter || inInner), true);
      }
    }
  };

  placeFinder(0, 0);
  placeFinder(0, n - 7);
  placeFinder(n - 7, 0);

  // Alignment pattern for versions >= 2
  if (spec.alignCenters.length > 0) {
    for (const cy of spec.alignCenters) {
      for (const cx of spec.alignCenters) {
        const overlapsFinder =
          (cy <= 8 && cx <= 8) || (cy <= 8 && cx >= n - 8) || (cy >= n - 8 && cx <= 8);
        if (overlapsFinder) continue;
        for (let dr = -2; dr <= 2; dr += 1) {
          for (let dc = -2; dc <= 2; dc += 1) {
            const dark = Math.max(Math.abs(dr), Math.abs(dc)) !== 1;
            setModule(cy + dr, cx + dc, dark, true);
          }
        }
      }
    }
  }

  // Timing patterns
  for (let i = 8; i < n - 8; i += 1) {
    const dark = i % 2 === 0;
    if (!isReserved[6]?.[i]) setModule(6, i, dark, true);
    if (!isReserved[i]?.[6]) setModule(i, 6, dark, true);
  }

  // Dark module
  setModule(4 * spec.version + 9, 8, true, true);

  // Reserve format info strips
  for (let i = 0; i < 9; i += 1) {
    if (!isReserved[8]?.[i]) setModule(8, i, false, true);
    if (!isReserved[i]?.[8]) setModule(i, 8, false, true);
  }
  for (let i = 0; i < 8; i += 1) {
    if (!isReserved[8]?.[n - 1 - i]) setModule(8, n - 1 - i, false, true);
    if (!isReserved[n - 1 - i]?.[8]) setModule(n - 1 - i, 8, false, true);
  }

  // Place data & EC bits in standard zig-zag
  const maskId = 0; // (r + c) % 2 === 0
  let bitIdx = 0;
  let goingUp = true;
  for (let col = n - 1; col >= 1; col -= 2) {
    if (col === 6) col -= 1;
    for (let step = 0; step < n; step += 1) {
      const r = goingUp ? n - 1 - step : step;
      for (let dc = 0; dc <= 1; dc += 1) {
        const c = col - dc;
        if (isReserved[r]?.[c]) continue;
        const bit = (allBits[bitIdx] ?? 0) === 1;
        bitIdx += 1;
        const masked = (r + c) % 2 === 0 ? !bit : bit;
        setModule(r, c, masked, false);
      }
    }
    goingUp = !goingUp;
  }

  // Write format info
  const fmt = encodeFormatInfo(maskId);
  for (let i = 0; i < 15; i += 1) {
    const bit = ((fmt >> i) & 1) === 1;
    if (i < 6) {
      setModule(i, 8, bit, true);
    } else if (i < 8) {
      setModule(i + 1, 8, bit, true);
    } else {
      setModule(n - 15 + i, 8, bit, true);
    }

    if (i < 8) {
      setModule(8, n - 1 - i, bit, true);
    } else if (i < 9) {
      setModule(8, 15 - i, bit, true);
    } else {
      setModule(8, 14 - i, bit, true);
    }
  }

  return modules.map((row) => row.map((cell) => Boolean(cell)));
}

export function QrCodeSvg({
  value,
  size = 168,
  label = 'Telegram QR login code',
  className,
  'data-testid': dataTestId = 'mtproto-qr-svg',
}: QrCodeSvgProps) {
  const { matrixSize, pathData } = useMemo(() => {
    const matrix = buildQrMatrix(value);
    const n = matrix.length;
    const parts: string[] = [];
    for (let r = 0; r < n; r += 1) {
      const row = matrix[r];
      if (!row) continue;
      for (let c = 0; c < n; c += 1) {
        if (row[c]) {
          parts.push(`M${c} ${r}h1v1h-1z`);
        }
      }
    }
    return {
      matrixSize: n,
      pathData: parts.join(''),
    };
  }, [value]);

  const quietZone = 3;
  const viewSize = matrixSize + quietZone * 2;

  return (
    <div
      className={['sen-qr-frame', className].filter(Boolean).join(' ')}
      style={{ width: size, height: size }}
    >
      <svg
        role="img"
        aria-label={label}
        data-testid={dataTestId}
        data-qr-value={value}
        width={size}
        height={size}
        viewBox={`-${quietZone} -${quietZone} ${viewSize} ${viewSize}`}
        shapeRendering="crispEdges"
      >
        <rect
          x={-quietZone}
          y={-quietZone}
          width={viewSize}
          height={viewSize}
          rx={1.5}
          fill="#FFFFFF"
        />
        <path d={pathData} fill="#141414" />
      </svg>
    </div>
  );
}
