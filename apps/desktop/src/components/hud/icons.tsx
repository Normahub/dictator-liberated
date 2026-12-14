import type { SVGProps } from 'react';

type IconProps = SVGProps<SVGSVGElement> & {
  readonly size?: number;
};

function baseProps(size: number, props: SVGProps<SVGSVGElement>): SVGProps<SVGSVGElement> {
  return {
    width: size,
    height: size,
    viewBox: '0 0 20 20',
    fill: 'none',
    stroke: 'currentColor',
    strokeWidth: 1.75,
    strokeLinecap: 'round',
    strokeLinejoin: 'round',
    'aria-hidden': true,
    ...props,
  };
}

export function MicGlyphIcon({ size = 16, ...props }: IconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <rect x="7" y="2.5" width="6" height="9.5" rx="3" />
      <path d="M4.25 9.75a5.75 5.75 0 0 0 11.5 0" />
      <path d="M10 15.5v2.25" />
      <path d="M7.25 17.75h5.5" />
    </svg>
  );
}

export function SparkCleanupIcon({ size = 16, ...props }: IconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M10 2.75l1.35 3.65L15 7.75l-3.65 1.35L10 12.75l-1.35-3.65L5 7.75l3.65-1.35L10 2.75Z" />
      <path d="M15.5 13.25l.65 1.6 1.6.65-1.6.65-.65 1.6-.65-1.6-1.6-.65 1.6-.65.65-1.6Z" />
    </svg>
  );
}

export function CheckCircleIcon({ size = 16, ...props }: IconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <circle cx="10" cy="10" r="7.25" />
      <path d="M6.85 10.15l2.15 2.15 4.25-4.5" />
    </svg>
  );
}

export function ClipboardNoticeIcon({ size = 16, ...props }: IconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <rect x="4.5" y="4" width="11" height="13.25" rx="2" />
      <path d="M7.75 4V3a1.25 1.25 0 0 1 1.25-1.25h2A1.25 1.25 0 0 1 12.25 3v1" />
      <path d="M7.5 9.75h5" />
      <path d="M7.5 12.75h3.5" />
    </svg>
  );
}

export function ShieldNoticeIcon({ size = 16, ...props }: IconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M10 2.5L4 5v4.5c0 3.7 2.55 6.85 6 7.95 3.45-1.1 6-4.25 6-7.95V5l-6-2.5Z" />
      <rect x="7.75" y="9.25" width="4.5" height="3.75" rx="1" />
      <path d="M8.5 9.25V8a1.5 1.5 0 0 1 3 0v1.25" />
    </svg>
  );
}

export function FocusSwitchIcon({ size = 16, ...props }: IconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <rect x="3" y="4.25" width="9" height="7.5" rx="1.5" />
      <path d="M8 15.75h7.5a1.5 1.5 0 0 0 1.5-1.5V8.5" />
      <path d="M12.5 8.5L15.25 5.75" />
      <path d="M12.5 5.75h2.75V8.5" />
    </svg>
  );
}

export function MonitorTargetIcon({ size = 16, ...props }: IconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <rect x="2.75" y="3.5" width="14.5" height="10" rx="1.75" />
      <path d="M7.25 16.5h5.5" />
      <path d="M10 13.5v3" />
    </svg>
  );
}

export function AlertTriangleIcon({ size = 16, ...props }: IconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M10 3.1L2.9 15.6a1.1 1.1 0 0 0 .96 1.65h12.28a1.1 1.1 0 0 0 .96-1.65L10 3.1Z" />
      <path d="M10 7.75v4" />
      <circle cx="10" cy="14" r="0.5" fill="currentColor" stroke="none" />
    </svg>
  );
}
