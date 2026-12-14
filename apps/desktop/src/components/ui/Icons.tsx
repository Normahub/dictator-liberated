import type { SVGProps } from 'react';

export type UiIconProps = SVGProps<SVGSVGElement> & {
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

/* Navigation & Layout Icons */
export function HomeNavIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M3.25 9.25L10 3.5l6.75 5.75" />
      <path d="M5 8.25v8a1 1 0 0 0 1 1h8a1 1 0 0 0 1-1v-8" />
      <path d="M8.5 17.25v-4.5h3v4.5" />
    </svg>
  );
}

export function MicIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <rect x="7" y="2.5" width="6" height="9.5" rx="3" />
      <path d="M4.25 9.75a5.75 5.75 0 0 0 11.5 0" />
      <path d="M10 15.5v2.25" />
      <path d="M7.25 17.75h5.5" />
    </svg>
  );
}

export function WaveformIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M3.5 8.5v3" />
      <path d="M6.75 5.5v9" />
      <path d="M10 3.25v13.5" />
      <path d="M13.25 6.25v7.5" />
      <path d="M16.5 8.5v3" />
    </svg>
  );
}

export function SparkleCpuIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <rect x="5.25" y="5.25" width="9.5" height="9.5" rx="2" />
      <path d="M8 2.5v2.75M12 2.5v2.75M8 14.75v2.75M12 14.75v2.75M2.5 8h2.75M2.5 12h2.75M14.75 8h2.75M14.75 12h2.75" />
      <circle cx="10" cy="10" r="1.5" />
    </svg>
  );
}

export function ComputerVmIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <rect x="2.75" y="3.5" width="14.5" height="10" rx="2" />
      <path d="M7 16.75h6" />
      <path d="M10 13.5v3.25" />
    </svg>
  );
}

export function PluginPuzzleIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M5 6.25h3.25a1.75 1.75 0 1 1 3.5 0H15a1 1 0 0 1 1 1v3.25a1.75 1.75 0 1 1 0 3.5V16a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1v-2.25a1.75 1.75 0 1 0 0-3.5V7.25a1 1 0 0 1 1-1Z" />
    </svg>
  );
}

export function MemoryBrainIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M10 4.5a3 3 0 0 0-5.75 1.25A2.75 2.75 0 0 0 3.5 11a2.75 2.75 0 0 0 2 4.65A2.5 2.5 0 0 0 10 16.5V4.5Z" />
      <path d="M10 4.5a3 3 0 0 1 5.75 1.25A2.75 2.75 0 0 1 16.5 11a2.75 2.75 0 0 1-2 4.65A2.5 2.5 0 0 1 10 16.5V4.5Z" />
      <path d="M7 8.5h1.25M11.75 11.5H13" />
    </svg>
  );
}

export function TelegramPaperPlaneIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="currentColor"
      aria-hidden="true"
      {...props}
    >
      <path d="M20.665 3.717l-17.73 6.837c-1.21.486-1.203 1.161-.222 1.462l4.552 1.42 10.532-6.645c.498-.303.953-.14.579.192l-8.533 7.701h-.002l.002.001-.314 4.692c.46 0 .663-.211.921-.46l2.211-2.15 4.599 3.397c.848.467 1.457.227 1.668-.785l3.019-14.228c.309-1.239-.473-1.8-1.282-1.434z" />
    </svg>
  );
}

export function HostDesktopIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <rect x="3" y="3.5" width="14" height="13" rx="2" />
      <path d="M3 7.25h14" />
      <path d="M6.25 10.5l2.25 1.75-2.25 1.75" />
      <path d="M10.25 14h3.5" />
    </svg>
  );
}

export function KeyVaultIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <circle cx="7" cy="10" r="3.5" />
      <path d="M10.5 10h6.75" />
      <path d="M14.5 10v2.5" />
      <path d="M16.75 10v2" />
    </svg>
  );
}

export function UpdatesDownloadIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M10 3.25v9" />
      <path d="M6.75 9.25L10 12.5l3.25-3.25" />
      <path d="M4 13.75v2a1 1 0 0 0 1 1h10a1 1 0 0 0 1-1v-2" />
    </svg>
  );
}

export function FlowBranchIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <circle cx="5.25" cy="5.25" r="2" />
      <circle cx="14.75" cy="10" r="2" />
      <circle cx="5.25" cy="14.75" r="2" />
      <path d="M7.25 5.25h2.5a2 2 0 0 1 2 2v5.5a2 2 0 0 1-2 2h-2.5" />
      <path d="M11.75 10h1" />
    </svg>
  );
}

export function TrayStackIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <rect x="3.25" y="3.5" width="13.5" height="13" rx="2.5" />
      <path d="M3.25 12h3.5l1.5 1.75h3.5L13.25 12h3.5" />
    </svg>
  );
}

export function ModalLayersIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <rect x="3" y="5" width="11.5" height="9.5" rx="2" />
      <path d="M6.5 16.5h9a2 2 0 0 0 2-2V7.5" />
    </svg>
  );
}

/* Security, Status & Utility Icons */
export function ShieldCheckIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M10 2.5L4 5v4.5c0 3.7 2.55 6.85 6 7.95 3.45-1.1 6-4.25 6-7.95V5l-6-2.5Z" />
      <path d="M7.25 10.25l1.9 1.9 3.6-3.9" />
    </svg>
  );
}

export function ShieldAlertIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M10 2.5L4 5v4.5c0 3.7 2.55 6.85 6 7.95 3.45-1.1 6-4.25 6-7.95V5l-6-2.5Z" />
      <rect x="7.75" y="9.25" width="4.5" height="3.75" rx="1" />
      <path d="M8.5 9.25V8a1.5 1.5 0 0 1 3 0v1.25" />
    </svg>
  );
}

export function CheckIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M4.5 10.5l3.5 3.5 7.5-8" />
    </svg>
  );
}

export function CheckCircleIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <circle cx="10" cy="10" r="7.25" />
      <path d="M6.85 10.15l2.15 2.15 4.25-4.5" />
    </svg>
  );
}

export function WarningTriangleIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M10 3.1L2.9 15.6a1.1 1.1 0 0 0 .96 1.65h12.28a1.1 1.1 0 0 0 .96-1.65L10 3.1Z" />
      <path d="M10 7.75v4" />
      <circle cx="10" cy="14" r="0.55" fill="currentColor" stroke="none" />
    </svg>
  );
}

export function InfoCircleIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <circle cx="10" cy="10" r="7.25" />
      <path d="M10 9.25v4" />
      <circle cx="10" cy="6.6" r="0.55" fill="currentColor" stroke="none" />
    </svg>
  );
}

export function CloseXIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M5.5 5.5l9 9M14.5 5.5l-9 9" />
    </svg>
  );
}

export function ChevronDownIcon({ size = 15, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M5.25 7.75L10 12.25l4.75-4.5" />
    </svg>
  );
}

export function ChevronRightIcon({ size = 15, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M7.75 5.25L12.25 10l-4.5 4.75" />
    </svg>
  );
}

export function ChevronLeftIcon({ size = 15, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M12.25 5.25L7.75 10l4.5 4.75" />
    </svg>
  );
}

export function SearchIcon({ size = 15, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <circle cx="9" cy="9" r="5.5" />
      <path d="M13.25 13.25L17 17" />
    </svg>
  );
}

export function CopyIcon({ size = 15, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <rect x="6.75" y="6.75" width="9.5" height="9.5" rx="1.75" />
      <path d="M13.25 6.75V5a1.5 1.5 0 0 0-1.5-1.5H5A1.5 1.5 0 0 0 3.5 5v6.75a1.5 1.5 0 0 0 1.5 1.5h1.75" />
    </svg>
  );
}

export function RefreshIcon({ size = 15, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M16.5 4.75v3.75h-3.75" />
      <path d="M15.75 12a6.25 6.25 0 1 1-1.35-6.65l2.1 2.15" />
    </svg>
  );
}

export function ExternalLinkIcon({ size = 14, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M11.5 3.5h5v5" />
      <path d="M9.5 10.5l7-7" />
      <path d="M15 11.75v3.5A1.75 1.75 0 0 1 13.25 17H4.75A1.75 1.75 0 0 1 3 15.25V6.75A1.75 1.75 0 0 1 4.75 5h3.5" />
    </svg>
  );
}

export function EyeIcon({ size = 15, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M2.5 10s2.75-4.75 7.5-4.75S17.5 10 17.5 10s-2.75 4.75-7.5 4.75S2.5 10 2.5 10Z" />
      <circle cx="10" cy="10" r="2.1" />
    </svg>
  );
}

export function EyeOffIcon({ size = 15, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M3.5 3.5l13 13" />
      <path d="M8.5 5.45A7.9 7.9 0 0 1 10 5.25c4.75 0 7.5 4.75 7.5 4.75a13.4 13.4 0 0 1-2.25 2.75" />
      <path d="M5.4 7.15A13.1 13.1 0 0 0 2.5 10s2.75 4.75 7.5 4.75c1.1 0 2.1-.25 3-.65" />
    </svg>
  );
}

export function FolderIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M3 5.5a1.5 1.5 0 0 1 1.5-1.5h3.25l1.75 2h6A1.5 1.5 0 0 1 17 7.5v7A1.5 1.5 0 0 1 15.5 16h-11A1.5 1.5 0 0 1 3 14.5v-9Z" />
    </svg>
  );
}

export function TerminalIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <rect x="2.75" y="4" width="14.5" height="12" rx="2" />
      <path d="M6 8.25L8.75 10.5 6 12.75" />
      <path d="M10.25 12.75h3.5" />
    </svg>
  );
}

export function PlayIcon({ size = 15, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M6.25 4.5l9 5.5-9 5.5V4.5Z" />
    </svg>
  );
}

export function StopSquareIcon({ size = 15, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <rect x="5.25" y="5.25" width="9.5" height="9.5" rx="1.75" />
    </svg>
  );
}

export function SlidersIcon({ size = 15, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M3.5 5.5h13M3.5 10h13M3.5 14.5h13" />
      <circle cx="7" cy="5.5" r="1.5" fill="var(--surface-card, #fff)" />
      <circle cx="13" cy="10" r="1.5" fill="var(--surface-card, #fff)" />
      <circle cx="8.5" cy="14.5" r="1.5" fill="var(--surface-card, #fff)" />
    </svg>
  );
}

export function SparkleIcon({ size = 15, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M10 2.75l1.35 3.65L15 7.75l-3.65 1.35L10 12.75l-1.35-3.65L5 7.75l3.65-1.35L10 2.75Z" />
      <path d="M15.5 13.25l.65 1.6 1.6.65-1.6.65-.65 1.6-.65-1.6-1.6-.65 1.6-.65.65-1.6Z" />
    </svg>
  );
}

export function MinusIcon({ size = 14, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M4.5 10h11" />
    </svg>
  );
}

export function PlusIcon({ size = 14, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M10 4.5v11M4.5 10h11" />
    </svg>
  );
}

export function TrashIcon({ size = 15, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M4 5.5h12" />
      <path d="M7.5 5.5V4a1 1 0 0 1 1-1h3a1 1 0 0 1 1 1v1.5" />
      <path d="M5.75 5.5l.75 10a1.25 1.25 0 0 0 1.25 1.15h4.5a1.25 1.25 0 0 0 1.25-1.15l.75-10" />
    </svg>
  );
}

export function GlobeIcon({ size = 15, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <circle cx="10" cy="10" r="7.25" />
      <path d="M2.85 10h14.3" />
      <path d="M10 2.75a10.5 10.5 0 0 1 0 14.5" />
      <path d="M10 2.75a10.5 10.5 0 0 0 0 14.5" />
    </svg>
  );
}

export function SunIcon({ size = 15, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <circle cx="10" cy="10" r="3.25" />
      <path d="M10 2.5v1.5M10 16v1.5M2.5 10H4M16 10h1.5M4.7 4.7l1.05 1.05M14.25 14.25l1.05 1.05M15.3 4.7l-1.05 1.05M5.75 14.25L4.7 15.3" />
    </svg>
  );
}

export function MoonIcon({ size = 15, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M15.5 12.2A6.25 6.25 0 0 1 7.8 4.5a6.5 6.5 0 1 0 7.7 7.7Z" />
    </svg>
  );
}

export function HardDriveIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <rect x="3" y="4.5" width="14" height="11" rx="2" />
      <path d="M3 11.5h14" />
      <circle cx="13.75" cy="13.5" r="0.65" fill="currentColor" stroke="none" />
    </svg>
  );
}

export function DictatorLiberatedCrestIcon({ size = 20, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <ellipse
        cx="10"
        cy="10"
        rx="7.5"
        ry="3.1"
        transform="rotate(-28 10 10)"
        strokeWidth="1.45"
      />
      <ellipse
        cx="10"
        cy="10"
        rx="7.5"
        ry="3.1"
        transform="rotate(28 10 10)"
        strokeWidth="1.45"
        opacity="0.7"
      />
      <circle cx="10" cy="10" r="2.1" fill="currentColor" stroke="none" />
      <circle cx="15.8" cy="6.6" r="1.15" fill="currentColor" stroke="none" />
      <circle cx="4.3" cy="13.4" r="1" fill="currentColor" stroke="none" />
      <circle cx="15.2" cy="13.3" r="0.95" fill="currentColor" stroke="none" />
    </svg>
  );
}

export function MoreHorizontalIcon({ size = 15, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <circle cx="5" cy="10" r="1" fill="currentColor" stroke="none" />
      <circle cx="10" cy="10" r="1" fill="currentColor" stroke="none" />
      <circle cx="15" cy="10" r="1" fill="currentColor" stroke="none" />
    </svg>
  );
}

export function ActivityIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M2.5 10.5h3l2-5.5 3.5 10 2.5-6.5 1.5 2h2.5" />
    </svg>
  );
}

export function BellIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M15 13.5H5a1 1 0 0 1-.8-1.6l1-1.35V8.25a4.8 4.8 0 0 1 9.6 0v2.3l1 1.35a1 1 0 0 1-.8 1.6Z" />
      <path d="M8.3 15.75a1.85 1.85 0 0 0 3.4 0" />
    </svg>
  );
}

export function CalendarIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <rect x="3" y="4.5" width="14" height="12.5" rx="2" />
      <path d="M3 8.5h14" />
      <path d="M6.75 2.75v3M13.25 2.75v3" />
    </svg>
  );
}

export function CodeIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M7 6.5L3.25 10 7 13.5" />
      <path d="M13 6.5L16.75 10 13 13.5" />
      <path d="M11 4.5L9 15.5" />
    </svg>
  );
}

export function DocumentIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M5.25 3h6.5L15.5 6.75V16a1.25 1.25 0 0 1-1.25 1.25h-9A1.25 1.25 0 0 1 4 16V4.25A1.25 1.25 0 0 1 5.25 3Z" />
      <path d="M11.5 3v4h4" />
      <path d="M7.25 10.25h5.5M7.25 13.25h4" />
    </svg>
  );
}

export function HistoryIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M3.5 4.75v3.5H7" />
      <path d="M4.2 12.1a6.25 6.25 0 1 0 .9-5.6L3.5 8.25" />
      <path d="M10 6.75V10l2.4 1.5" />
    </svg>
  );
}

export function LinkIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M8.5 11.5l3-3" />
      <path d="M7 14.5l-1.5 1.5a2.65 2.65 0 0 1-3.75-3.75L4.5 9.5a2.65 2.65 0 0 1 3.75 0" />
      <path d="M13 5.5l1.5-1.5a2.65 2.65 0 0 1 3.75 3.75L15.5 10.5a2.65 2.65 0 0 1-3.75 0" />
    </svg>
  );
}

export function PackageIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M10 2.75l6.5 3.6v7.3L10 17.25l-6.5-3.6v-7.3L10 2.75Z" />
      <path d="M3.5 6.35L10 10l6.5-3.65" />
      <path d="M10 10v7.25" />
    </svg>
  );
}

export function VolumeIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M3.5 8h3l4.25-3.5v11L6.5 12h-3V8Z" />
      <path d="M13.5 7.5a3.75 3.75 0 0 1 0 5" />
      <path d="M15.75 5.25a6.75 6.75 0 0 1 0 9.5" />
    </svg>
  );
}

export function WrenchIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M13.2 3.8a3.75 3.75 0 0 0-4.95 4.95l-4.5 4.5a1.5 1.5 0 1 0 2.12 2.12l4.5-4.5a3.75 3.75 0 0 0 4.95-4.95l-2.1 2.1-2.12-2.12 2.1-2.1Z" />
    </svg>
  );
}

export function ChatBubbleIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M4 5.25A2.25 2.25 0 0 1 6.25 3h7.5A2.25 2.25 0 0 1 16 5.25v6.5A2.25 2.25 0 0 1 13.75 14H8.25L4.5 17v-3h-.25A2.25 2.25 0 0 1 4 11.75v-6.5Z" />
    </svg>
  );
}

export function SendIcon({ size = 15, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M10 15.75V4.5" />
      <path d="M5.5 9L10 4.5 14.5 9" />
    </svg>
  );
}

export function EditIcon({ size = 15, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M13.6 3.6a1.75 1.75 0 0 1 2.48 2.48L7.25 14.9 3.75 16l1.1-3.5 8.75-8.9Z" />
      <path d="M11.75 5.45l2.48 2.48" />
    </svg>
  );
}

export function StopIcon({ size = 15, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <rect x="5.25" y="5.25" width="9.5" height="9.5" rx="2" fill="currentColor" stroke="none" />
    </svg>
  );
}

export function LogOutIcon({ size = 15, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M8.5 3.5H5a1.5 1.5 0 0 0-1.5 1.5v10A1.5 1.5 0 0 0 5 16.5h3.5" />
      <path d="M12.25 6.5L16.25 10l-4 3.5" />
      <path d="M8 10h8.25" />
    </svg>
  );
}

export function MenuIcon({ size = 16, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <path d="M3.5 5.5h13" />
      <path d="M3.5 10h13" />
      <path d="M3.5 14.5h13" />
    </svg>
  );
}

export function KeyboardIcon({ size = 15, ...props }: UiIconProps) {
  return (
    <svg {...baseProps(size, props)}>
      <rect x="2.25" y="4.75" width="15.5" height="10.5" rx="2" />
      <path d="M5.5 8h.01" />
      <path d="M8.5 8h.01" />
      <path d="M11.5 8h.01" />
      <path d="M14.5 8h.01" />
      <path d="M6.5 10.75h.01" />
      <path d="M10 10.75h.01" />
      <path d="M13.5 10.75h.01" />
      <path d="M7 13.25h6" />
    </svg>
  );
}
