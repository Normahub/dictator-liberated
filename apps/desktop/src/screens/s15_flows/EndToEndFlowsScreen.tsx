import { useEffect, useMemo, useState } from 'react';
import { createTranslator } from '@dictator-liberated/i18n';
import { isWindowBackgrounded } from '../../utils/windowVisibility';
import {
  SCREEN_STATE_INVENTORY,
  useBridge,
  type AnyScreenStateId,
  type FlowsStateId,
  type ScreenId,
} from '../../bridge';
import {
  Badge,
  Button,
  Card,
  ChevronLeftIcon,
  ChevronRightIcon,
  FlowBranchIcon,
  Meter,
  PlayIcon,
  SectionHeader,
  StopSquareIcon,
  Tabs,
  WarningTriangleIcon,
} from '../../components/ui';
import { useMotion } from '../../theme';
import '../s09_s15_styles.css';

export interface EndToEndFlowsScreenProps {
  readonly stateOverride?: FlowsStateId;
  readonly highlightedSetting?: string;
  readonly onNavigateScreen?: (screen: ScreenId, state?: AnyScreenStateId) => void;
}

const FLOW_STATES = SCREEN_STATE_INVENTORY['screen-flows'];

interface FlowStepNode {
  readonly badge: string;
  readonly title: string;
  readonly desc: string;
  readonly invariant: string;
  readonly targetScreen: ScreenId;
  readonly targetState: AnyScreenStateId;
  readonly isBranch?: boolean;
}

interface FlowDefinition {
  readonly id: FlowsStateId;
  readonly layer: string;
  readonly badge: string;
  readonly scopeTag: 'v1' | 'v2-extension';
  readonly steps: readonly FlowStepNode[];
}

const FLOW_DEFS: Record<FlowsStateId, FlowDefinition> = {
  'flow-pairing': {
    id: 'flow-pairing',
    layer: 'FlowTrack_FirstRunPairing',
    badge: 'HOST + VAULT + VM',
    scopeTag: 'v1',
    steps: [
      {
        badge: '1. LAUNCH',
        title: 'Single-Instance Lock (8s)',
        desc: 'Setup incomplete opens Main Window to Home 3-Step Journey.',
        invariant: 'Login-launch closed-window policy engages once BotFather + Model + VM are ready.',
        targetScreen: 'screen-home',
        targetState: 'fresh',
      },
      {
        badge: '2. BOTFATHER TOKEN',
        title: 'BotFatherTransport Validation',
        desc: 'Validates @BotFather token and stores it in OS Secret Vault.',
        invariant: 'All v1 Telegram communication routes through BotFatherTransport.',
        targetScreen: 'screen-messaging',
        targetState: 'bot-disabled-token',
      },
      {
        badge: '3. PAIR SEAL',
        title: '8-Char CSPRNG + HMAC Seal',
        desc: 'Generates XXXX-XXXX code; owner confirms via /start <CODE> in DM.',
        invariant: '32-byte CSPRNG secret in OS Secret Vault; HMAC-SHA256 seal; 20-failure burn.',
        targetScreen: 'screen-messaging',
        targetState: 'bot-pairing',
      },
      {
        badge: '4. MODEL + VM',
        title: 'Key + Golden / Debian 13',
        desc: 'Vaults AI key on host; verifies 4 USTAR tar+zstd golden layers.',
        invariant: 'Real keys stay in host OS Secret Vault; guest uses per-boot vsock bearer.',
        targetScreen: 'screen-model',
        targetState: 'configured',
      },
      {
        badge: 'RECOVERY',
        title: 'Decline / Network Failure',
        desc: '8-host preflight check + auto-retry (5m / 10m, max 3); progressive cooldown on decline.',
        invariant: 'Meet-semilattice sealing quarantines external policy tampering.',
        targetScreen: 'screen-home',
        targetState: 'error-recovery',
        isBranch: true,
      },
    ],
  },
  'flow-dictation': {
    id: 'flow-dictation',
    layer: 'FlowTrack_Dictation',
    badge: 'AUDIO + ASR + CLIPBOARD',
    scopeTag: 'v1',
    steps: [
      {
        badge: '1. ARMED',
        title: 'Global Tap + 450ms Pre-Roll',
        desc: 'Snapshots frontmost app, caret bounds, and clipboard (flags concealed items).',
        invariant: '10s circular 16 kHz mono f32 buffer prevents clipped opening syllables.',
        targetScreen: 'screen-hud',
        targetState: 'hidden-armed',
      },
      {
        badge: '2. RECORDING',
        title: 'Promote & HUD',
        desc: 'Tracks speech start and adjusts audio levels cleanly.',
        invariant: 'Monitors input state smoothly while recording.',
        targetScreen: 'screen-hud',
        targetState: 'listening',
      },
      {
        badge: '3. ASR RACE',
        title: 'Multi-Locale Recognition',
        desc: 'Races candidate languages and falls back to Whisper if needed.',
        invariant: 'Whisper runs isolated inside the virtual computer.',
        targetScreen: 'screen-hud',
        targetState: 'transcribing',
      },
      {
        badge: '4. INSERT',
        title: 'Cleanup / Live / Paste',
        desc: 'Validates AI cleanup (60%–130% words, 4-char stems); restores clipboard at 500ms.',
        invariant: 'Skips AI cleanup and synthetic paste in password/secure fields.',
        targetScreen: 'screen-hud',
        targetState: 'insertion',
      },
      {
        badge: 'FALLBACK',
        title: 'Focus Moved / Secure Field',
        desc: 'Aborts password fields; routes focus-moved/VM-desktop to clipboard + 2.8s notice.',
        invariant: 'Concealed password-manager clipboard snapshots are never restored.',
        targetScreen: 'screen-dictation',
        targetState: 'cleanup-policy',
        isBranch: true,
      },
    ],
  },
  'flow-remote-approval': {
    id: 'flow-remote-approval',
    layer: 'FlowTrack_RemoteApproval',
    badge: 'PROXY + SECURITY ROUTER',
    scopeTag: 'v1',
    steps: [
      {
        badge: '1. TOOL CALL',
        title: 'Guest -> Vsock 8080',
        desc: 'Host proxy attributes caller chat and enters 9-step Central Security Router.',
        invariant: 'Pre-Tool-Call Guard hook (SHA-256 verified, 210s timeout) checks bounds.',
        targetScreen: 'screen-computer',
        targetState: 'running-stats',
      },
      {
        badge: '2. POLICY GATE',
        title: 'Policy & Safety Check',
        desc: 'Checks network safety and active policy rules.',
        invariant: 'Service login codes, Secret Chats, and blocked chats cannot be overridden.',
        targetScreen: 'screen-messaging',
        targetState: 'policy-matrix',
      },
      {
        badge: '3. DUAL PROMPT',
        title: 'Desktop + Bot (12h)',
        desc: 'Simultaneously shows Desktop Alert and BotFather inline keyboard.',
        invariant: 'Approve button never binds Return/Enter; Escape always declines.',
        targetScreen: 'screen-modals',
        targetState: 'host-confirm',
      },
      {
        badge: '4. WINNER LOCK',
        title: 'Atomic First-Claim',
        desc: 'First responder claims lock, dismisses losing channel, re-verifies revision, and executes.',
        invariant: '32-hex callback token prevents replay across 12h confirmation lifetime.',
        targetScreen: 'screen-modals',
        targetState: 'dual-channel',
      },
      {
        badge: 'COOLDOWN',
        title: 'Decline / Timeout',
        desc: 'Cancels queued session prompts and enforces 10m silence cooldown.',
        invariant: 'Audited to JSONL activity log.',
        targetScreen: 'screen-messaging',
        targetState: 'activity-log',
        isBranch: true,
      },
    ],
  },
  'flow-storage-migration': {
    id: 'flow-storage-migration',
    layer: 'FlowTrack_StorageMigration',
    badge: 'TWO-ROOT PERSISTENCE',
    scopeTag: 'v1',
    steps: [
      {
        badge: '1. VALIDATE',
        title: 'Stop VM + Inspect Volume',
        desc: 'Checks sparse support, case sensitivity, max file size, and free space + 1 GiB reserve.',
        invariant: 'Config, keys, journal, and memory remain in the local config root.',
        targetScreen: 'screen-computer',
        targetState: 'local-storage',
      },
      {
        badge: '2. COPY & VERIFY',
        title: 'CoW / Sparse Exclusive Copy',
        desc: 'Polls allocated size every 0.5s; verifies exact byte sizes; rolls back on error.',
        invariant: 'Atomic replacement and owner-only 0700/0600 ACLs preserved.',
        targetScreen: 'screen-computer',
        targetState: 'external-migration',
      },
      {
        badge: '3. ATOMIC SWAP',
        title: 'Update Config -> Delete Old',
        desc: 'Switches VmStorageRoot pointer atomically before removing source files.',
        invariant: 'Pre-reset 3-slot copies (7d TTL) remain intact on relocated root.',
        targetScreen: 'screen-computer',
        targetState: 'snapshot-reset',
      },
      {
        badge: '4. LIVE UNPLUG',
        title: 'Pre-Unmount -> Remount',
        desc: 'Stops VM cleanly and arms auto-resume; blocks duplicate local VM creation.',
        invariant: 'Remounting external drive clears error and restarts cleanly.',
        targetScreen: 'screen-computer',
        targetState: 'external-migration',
        isBranch: true,
      },
    ],
  },
  'flow-addon-lifecycle': {
    id: 'flow-addon-lifecycle',
    layer: 'FlowTrack_AddonLifecycle',
    badge: 'SANDBOXED COMPILER',
    scopeTag: 'v2-extension',
    steps: [
      {
        badge: '1. V1 PREVIEW',
        title: 'BotFather Declarative Widgets',
        desc: 'Review Cards and compact Table Cards render via Telegram Bot.',
        invariant: 'Active in v1: single-file widget syntax check and day/night preview.',
        targetScreen: 'screen-plugins',
        targetState: 'ai-addons',
      },
      {
        badge: '2. V2 DRAFT',
        title: 'Add-on Drafts (v2)',
        desc: 'Telegram Desktop UI Design Lane deferred to v2.',
        invariant: 'Requires explicit approval before compilation.',
        targetScreen: 'screen-plugins',
        targetState: 'ai-addons',
      },
      {
        badge: '3. COMPILE',
        title: 'Sandboxed Compiler (v2)',
        desc: 'Validates add-on layout and assets inside an isolated sandbox.',
        invariant: 'Dual-theme preview and offline sample testing.',
        targetScreen: 'screen-plugins',
        targetState: 'ai-addons',
      },
      {
        badge: '4. CONFIRM & UNDO',
        title: 'Host-Only Confirmation (v2)',
        desc: 'Install and rollback always require confirmation on this computer.',
        invariant: 'One-click Undo rollback.',
        targetScreen: 'screen-plugins',
        targetState: 'ai-addons',
        isBranch: true,
      },
    ],
  },
};

const FLOW_LABELS: Record<FlowsStateId, string> = {
  'flow-pairing': '1. Pairing & Setup',
  'flow-dictation': '2. Voice Dictation',
  'flow-remote-approval': '3. Remote Approval',
  'flow-storage-migration': '4. Storage Migration',
  'flow-addon-lifecycle': '5. Widgets & Add-Ons',
};

export function EndToEndFlowsScreen({
  stateOverride,
  onNavigateScreen,
}: EndToEndFlowsScreenProps) {
  const { snapshot, runAction, pushToast } = useBridge();
  const { reducedMotion } = useMotion();
  const tr = useMemo(() => createTranslator(snapshot.locale), [snapshot.locale]);

  const activeState: FlowsStateId = stateOverride ?? snapshot.activeStates['screen-flows'];
  const flowDef = FLOW_DEFS[activeState];

  const isDebugStateBarVisible =
    import.meta.env.DEV &&
    typeof window !== 'undefined' &&
    new URLSearchParams(window.location.search).get('debug') === '1';

  const handleActionError = (err: unknown) => {
    pushToast({
      id: `flows-err-${Date.now()}`,
      text: err instanceof Error ? err.message : String(err),
      tone: 'error',
    });
  };

  const [selectedStepIdx, setSelectedStepIdx] = useState(0);
  const [autoPlaying, setAutoPlaying] = useState(false);

  useEffect(() => {
    setSelectedStepIdx(0);
    setAutoPlaying(false);
  }, [activeState]);

  useEffect(() => {
    if (!autoPlaying) return undefined;
    const timer = window.setInterval(() => {
      if (isWindowBackgrounded()) return;
      setSelectedStepIdx((prev) => (prev + 1) % flowDef.steps.length);
    }, 1800);
    return () => {
      window.clearInterval(timer);
    };
  }, [autoPlaying, flowDef.steps.length]);

  const clampedStepIdx = Math.min(selectedStepIdx, flowDef.steps.length - 1);
  const currentStep = flowDef.steps[clampedStepIdx] ?? flowDef.steps[0];

  const flowTitleKeyMap: Record<FlowsStateId, string> = {
    'flow-pairing': tr.t('flows.flow1.title'),
    'flow-dictation': tr.t('flows.flow2.title'),
    'flow-remote-approval': tr.t('flows.flow3.title'),
    'flow-storage-migration': tr.t('flows.flow4.title'),
    'flow-addon-lifecycle': tr.t('flows.flow5.title'),
  };

  const switchState = (next: FlowsStateId) => {
    void runAction((b) => b.setScreenState('screen-flows', next)).catch(handleActionError);
  };

  return (
    <div
      className="sen-screen-root motion-panel"
      data-layer="Screen_EndToEndFlows"
      data-screen="screen-flows"
      data-state={activeState}
      data-reduced-motion={reducedMotion ? 'true' : 'false'}
      dir={tr.direction}
    >
      {isDebugStateBarVisible ? (
        <div className="sen-screen-statebar">
          <span className="sen-screen-statebar-title">
            <FlowBranchIcon size={15} />
            <span>{tr.t('nav.screen.flows')}</span>
          </span>
          <div className="sen-state-pills" role="group" aria-label="End-to-end flow states">
            {FLOW_STATES.map((st) => (
              <button
                key={st}
                type="button"
                data-state-switch={st}
                aria-pressed={activeState === st}
                className={['sen-state-pill', activeState === st ? 'is-active' : '']
                  .filter(Boolean)
                  .join(' ')}
                onClick={() => {
                  switchState(st);
                }}
              >
                {FLOW_LABELS[st]}
              </button>
            ))}
          </div>
        </div>
      ) : null}

      <div className="sen-sticky-bar">
        <Tabs
          ariaLabel="End-to-end flow journeys"
          value={activeState}
          onChange={switchState}
          items={FLOW_STATES.map((st) => ({
            id: st,
            label: FLOW_LABELS[st],
          }))}
        />
        <div style={{ display: 'inline-flex', gap: 6, alignItems: 'center' }}>
          <Button
            size="sm"
            icon={tr.isRtl ? <ChevronRightIcon size={13} /> : <ChevronLeftIcon size={13} />}
            disabled={clampedStepIdx === 0}
            data-testid="flow-prev-step-btn"
            onClick={() => {
              setSelectedStepIdx((i) => Math.max(0, i - 1));
            }}
          >
            {tr.t('common.back')}
          </Button>
          <Button
            size="sm"
            variant="primary"
            icon={autoPlaying ? <StopSquareIcon size={13} /> : <PlayIcon size={13} />}
            data-testid="flow-autoplay-btn"
            onClick={() => {
              setAutoPlaying((p) => !p);
            }}
          >
            {autoPlaying ? tr.t('common.stop') : 'Step Walk'}
          </Button>
          <Button
            size="sm"
            icon={tr.isRtl ? <ChevronLeftIcon size={13} /> : <ChevronRightIcon size={13} />}
            disabled={clampedStepIdx >= flowDef.steps.length - 1}
            data-testid="flow-next-step-btn"
            onClick={() => {
              setSelectedStepIdx((i) => Math.min(flowDef.steps.length - 1, i + 1));
            }}
          >
            {tr.t('common.continue')}
          </Button>
        </div>
      </div>

      {flowDef.scopeTag === 'v2-extension' ? (
        <Card variant="alert">
          <SectionHeader
            icon={<WarningTriangleIcon size={16} />}
            title={tr.t('flows.flow5.title')}
            subtitle={tr.t('flows.flow5.v2Note')}
            actions={<Badge tone="warning">v1 WIDGETS ACTIVE · v2 DESIGN LANE DEFERRED</Badge>}
          />
        </Card>
      ) : null}

      <Card data-layer={flowDef.layer}>
        <SectionHeader
          icon={<FlowBranchIcon size={16} />}
          title={flowTitleKeyMap[activeState]}
          subtitle={`Step ${clampedStepIdx + 1} of ${flowDef.steps.length}`}
          actions={<Badge>{flowDef.badge}</Badge>}
        />

        <Meter
          value={clampedStepIdx + 1}
          max={flowDef.steps.length}
          tone={currentStep?.isBranch ? 'warning' : 'primary'}
        />

        <div className="sen-flow-track" role="listbox" aria-label={flowTitleKeyMap[activeState]}>
          {flowDef.steps.map((step, idx) => {
            const isActive = idx === clampedStepIdx;
            return (
              <button
                key={step.badge}
                type="button"
                role="option"
                aria-selected={isActive}
                data-testid={`flow-step-${idx}`}
                className={[
                  'sen-flow-node',
                  isActive ? 'is-active' : '',
                  step.isBranch ? 'is-branch' : '',
                ]
                  .filter(Boolean)
                  .join(' ')}
                onClick={() => {
                  setAutoPlaying(false);
                  setSelectedStepIdx(idx);
                }}
              >
                <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 6 }}>
                  <Badge tone={isActive ? 'primary' : step.isBranch ? 'warning' : 'neutral'}>
                    {step.badge}
                  </Badge>
                  <span className="sen-flow-step-arrow">
                    <ChevronRightIcon size={13} />
                  </span>
                </div>
                <div style={{ fontSize: 13, fontWeight: 650 }}>{step.title}</div>
                <div style={{ fontSize: 12, color: 'var(--text-secondary)', lineHeight: 1.4 }}>
                  {step.desc}
                </div>
              </button>
            );
          })}
        </div>

        {currentStep ? (
          <div className="sen-callout-accent" data-testid="flow-active-step-detail">
            <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
              <div>
                <div style={{ fontSize: 13, fontWeight: 650 }}>
                  {currentStep.badge}: {currentStep.title}
                </div>
                <div style={{ fontSize: 12, color: 'var(--text-secondary)', marginTop: 2 }}>
                  {currentStep.invariant}
                </div>
              </div>
              <Button
                size="sm"
                variant="primary"
                data-testid="flow-inspect-screen-btn"
                onClick={() => {
                  if (onNavigateScreen) {
                    onNavigateScreen(currentStep.targetScreen, currentStep.targetState);
                  } else {
                    void runAction((b) =>
                      b.navigate(currentStep.targetScreen, currentStep.targetState),
                    ).catch(handleActionError);
                  }
                }}
              >
                {tr.t('common.inspect')}: <bdi dir="ltr">{currentStep.targetScreen}</bdi>
              </Button>
            </div>
          </div>
        ) : null}
      </Card>
    </div>
  );
}
