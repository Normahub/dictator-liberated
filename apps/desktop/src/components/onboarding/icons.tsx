import type { SVGProps } from 'react';

type IconProps = SVGProps<SVGSVGElement> & {
  readonly size?: number;
};

function iconBase(size: number, props: SVGProps<SVGSVGElement>): SVGProps<SVGSVGElement> {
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

export function MicIcon({ size = 18, ...props }: IconProps) {
  return (
    <svg {...iconBase(size, props)}>
      <rect x="7" y="2.5" width="6" height="9.5" rx="3" />
      <path d="M4.25 9.75a5.75 5.75 0 0 0 11.5 0" />
      <path d="M10 15.5v2.25" />
      <path d="M7.25 17.75h5.5" />
    </svg>
  );
}

export function ShieldCheckIcon({ size = 18, ...props }: IconProps) {
  return (
    <svg {...iconBase(size, props)}>
      <path d="M10 2.5L4 5v4.5c0 3.7 2.55 6.85 6 7.95 3.45-1.1 6-4.25 6-7.95V5l-6-2.5Z" />
      <path d="M7.25 10.25l1.9 1.9 3.6-3.9" />
    </svg>
  );
}

export function ShieldAlertIcon({ size = 18, ...props }: IconProps) {
  return (
    <svg {...iconBase(size, props)}>
      <path d="M10 2.5L4 5v4.5c0 3.7 2.55 6.85 6 7.95 3.45-1.1 6-4.25 6-7.95V5l-6-2.5Z" />
      <path d="M10 7.25v3.5" />
      <circle cx="10" cy="13.4" r="0.6" fill="currentColor" stroke="none" />
    </svg>
  );
}

export function AccessibilityKeyIcon({ size = 18, ...props }: IconProps) {
  return (
    <svg {...iconBase(size, props)}>
      <rect x="2.75" y="4.5" width="14.5" height="11" rx="2.25" />
      <path d="M6 8.5h1.5" />
      <path d="M10 8.5h1.5" />
      <path d="M14 8.5h.5" />
      <path d="M6.5 12h7" />
    </svg>
  );
}

export function GlobeSpeechIcon({ size = 18, ...props }: IconProps) {
  return (
    <svg {...iconBase(size, props)}>
      <circle cx="10" cy="10" r="7.25" />
      <path d="M2.85 10h14.3" />
      <path d="M10 2.75a10.5 10.5 0 0 1 0 14.5" />
      <path d="M10 2.75a10.5 10.5 0 0 0 0 14.5" />
    </svg>
  );
}

export function CpuChipIcon({ size = 18, ...props }: IconProps) {
  return (
    <svg {...iconBase(size, props)}>
      <rect x="5.5" y="5.5" width="9" height="9" rx="1.75" />
      <path d="M8 2.75v2.75M12 2.75v2.75M8 14.5v2.75M12 14.5v2.75M2.75 8h2.75M2.75 12h2.75M14.5 8h2.75M14.5 12h2.75" />
    </svg>
  );
}

export function CheckIcon({ size = 16, ...props }: IconProps) {
  return (
    <svg {...iconBase(size, props)}>
      <path d="M4.5 10.5l3.5 3.5 7.5-8" />
    </svg>
  );
}

export function ChevronDownIcon({ size = 15, ...props }: IconProps) {
  return (
    <svg {...iconBase(size, props)}>
      <path d="M5.25 7.75L10 12.25l4.75-4.5" />
    </svg>
  );
}

export function ExternalLinkIcon({ size = 14, ...props }: IconProps) {
  return (
    <svg {...iconBase(size, props)}>
      <path d="M11.5 3.5h5v5" />
      <path d="M9.5 10.5l7-7" />
      <path d="M15 11.75v3.5A1.75 1.75 0 0 1 13.25 17H4.75A1.75 1.75 0 0 1 3 15.25V6.75A1.75 1.75 0 0 1 4.75 5h3.5" />
    </svg>
  );
}

export function DragGripIcon({ size = 16, ...props }: IconProps) {
  return (
    <svg {...iconBase(size, props)}>
      <circle cx="7" cy="6" r="0.85" fill="currentColor" stroke="none" />
      <circle cx="13" cy="6" r="0.85" fill="currentColor" stroke="none" />
      <circle cx="7" cy="10" r="0.85" fill="currentColor" stroke="none" />
      <circle cx="13" cy="10" r="0.85" fill="currentColor" stroke="none" />
      <circle cx="7" cy="14" r="0.85" fill="currentColor" stroke="none" />
      <circle cx="13" cy="14" r="0.85" fill="currentColor" stroke="none" />
    </svg>
  );
}

export function RefreshIcon({ size = 16, ...props }: IconProps) {
  return (
    <svg {...iconBase(size, props)}>
      <path d="M16.5 4.75v3.75h-3.75" />
      <path d="M15.75 12a6.25 6.25 0 1 1-1.35-6.65l2.1 2.15" />
    </svg>
  );
}

export function WaveformPipelineIllustration() {
  return (
    <svg
      className="sen-ob-illustration"
      viewBox="0 0 360 112"
      fill="none"
      aria-hidden="true"
    >
      <rect
        x="14"
        y="22"
        width="88"
        height="68"
        rx="12"
        stroke="currentColor"
        strokeOpacity="0.22"
        strokeWidth="1.5"
      />
      <rect
        x="30"
        y="38"
        width="56"
        height="26"
        rx="6"
        stroke="currentColor"
        strokeWidth="1.75"
      />
      <path d="M42 51h32" stroke="currentColor" strokeWidth="1.75" strokeLinecap="round" />
      <circle cx="58" cy="76" r="3" fill="currentColor" fillOpacity="0.4" />

      <path
        d="M110 56h28"
        stroke="currentColor"
        strokeOpacity="0.45"
        strokeWidth="1.75"
        strokeLinecap="round"
        strokeDasharray="3 4"
      />

      <rect
        x="144"
        y="16"
        width="72"
        height="80"
        rx="14"
        stroke="var(--accent-primary, #161616)"
        strokeWidth="1.75"
      />
      <path
        d="M162 60v-8M171 66V46M180 72V40M189 65V47M198 59v-6"
        stroke="var(--accent-primary, #161616)"
        strokeWidth="2.2"
        strokeLinecap="round"
      />

      <path
        d="M222 56h28"
        stroke="currentColor"
        strokeOpacity="0.45"
        strokeWidth="1.75"
        strokeLinecap="round"
        strokeDasharray="3 4"
      />

      <rect
        x="258"
        y="22"
        width="88"
        height="68"
        rx="12"
        stroke="currentColor"
        strokeOpacity="0.22"
        strokeWidth="1.5"
      />
      <path
        d="M276 44h52M276 56h38M276 68h26"
        stroke="currentColor"
        strokeWidth="1.75"
        strokeLinecap="round"
      />
      <circle cx="318" cy="68" r="3" fill="var(--accent-healthy, #059669)" />
    </svg>
  );
}
