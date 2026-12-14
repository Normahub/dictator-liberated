use std::collections::VecDeque;

use dictator_liberated_platform_common::InputAndAccessibility;

use crate::dictation::config::{ModifierSide, ShortcutBinding, ShortcutMode};
use crate::error::CoreResult;

pub const HOLD_DOUBLE_TAP_WINDOW_NS: u64 = 300 * 1_000_000;
pub const BOTH_SIDES_CHORD_WINDOW_NS: u64 = 80 * 1_000_000;
pub const CHORD_GRACE_NS: u64 = 40 * 1_000_000;
pub const NEUTRAL_STABILIZATION_NS: u64 = 100 * 1_000_000;
pub const TAP_DISABLE_WATCHDOG_NS: u64 = 5_000 * 1_000_000;
pub const STALE_POLL_INTERVAL_MS: u64 = 50;
pub const PHYSICAL_KEY_HISTORY_CAP: usize = 8;

// Abstract modifier bitflags
pub const MOD_CTRL: u32 = 1 << 0;
pub const MOD_ALT: u32 = 1 << 1;
pub const MOD_SHIFT: u32 = 1 << 2;
pub const MOD_SUPER: u32 = 1 << 3;
pub const MOD_FN: u32 = 1 << 4;

// Left/right side bitflags for `side_mask`
pub const SIDE_CTRL_L: u32 = 1 << 0;
pub const SIDE_CTRL_R: u32 = 1 << 1;
pub const SIDE_ALT_L: u32 = 1 << 2;
pub const SIDE_ALT_R: u32 = 1 << 3;
pub const SIDE_SHIFT_L: u32 = 1 << 4;
pub const SIDE_SHIFT_R: u32 = 1 << 5;
pub const SIDE_SUPER_L: u32 = 1 << 6;
pub const SIDE_SUPER_R: u32 = 1 << 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GestureState {
    Idle {
        last_release_ns: Option<u64>,
    },
    FirstTapPressed {
        press_ns: u64,
    },
    AwaitingSecondTap {
        release_ns: u64,
    },
    SecondTapPressed {
        press_ns: u64,
    },
    Recording {
        press_ns: u64,
        prev_release_ns: Option<u64>,
        chord_breaker_sent: bool,
    },
    Locked {
        locked_at_ns: u64,
    },
    Dirty {
        dirty_since_ns: u64,
        neutral_since_ns: Option<u64>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GestureInput {
    ModifierChanged {
        modifiers: u32,
        side_mask: u32,
        timestamp_ns: u64,
    },
    KeyDown {
        key_code: u32,
        modifiers: u32,
        side_mask: u32,
        is_repeat: bool,
        is_raw_hardware: bool,
        timestamp_ns: u64,
    },
    KeyUp {
        key_code: u32,
        modifiers: u32,
        side_mask: u32,
        timestamp_ns: u64,
    },
    MouseDown {
        timestamp_ns: u64,
    },
    TapDisabled {
        timestamp_ns: u64,
    },
    Tick {
        timestamp_ns: u64,
    },
    PhysicalNeutralPoll {
        is_neutral: bool,
        timestamp_ns: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GestureAction {
    Start {
        timestamp_ns: u64,
    },
    Finish {
        timestamp_ns: u64,
    },
    Discard {
        cause: String,
        timestamp_ns: u64,
    },
    Cancel {
        via_shortcut: bool,
        timestamp_ns: u64,
    },
    EmitChordBreaker,
}

/// Global Shortcut Gesture State Machine (Ch 12.2): handles all 4 modes, 300ms hold/double-tap,
/// 80ms dual-side chord, 40ms chord grace, 100ms neutral stabilization, 5s watchdog, and chord-breaker.
pub struct GestureStateMachine {
    binding: ShortcutBinding,
    cancel_binding: ShortcutBinding,
    mode: ShortcutMode,
    tap_or_hold_in_tap_mode: bool,
    state: GestureState,
    suspended: bool,
    recovery_fence_ns: u64,
    first_side_seen_ns: Option<u64>,
    physical_history: VecDeque<(u32, u64)>,
}

impl GestureStateMachine {
    #[must_use]
    pub fn new(
        binding: ShortcutBinding,
        cancel_binding: ShortcutBinding,
        raw_mode: ShortcutMode,
        tap_or_hold_in_tap_mode: bool,
    ) -> Self {
        let mode = if raw_mode == ShortcutMode::DoubleTap && binding.is_modifier_only() {
            ShortcutMode::HoldOrDoubleTap
        } else {
            raw_mode
        };
        Self {
            binding,
            cancel_binding,
            mode,
            tap_or_hold_in_tap_mode,
            state: GestureState::Idle {
                last_release_ns: None,
            },
            suspended: false,
            recovery_fence_ns: 0,
            first_side_seen_ns: None,
            physical_history: VecDeque::with_capacity(PHYSICAL_KEY_HISTORY_CAP),
        }
    }

    #[must_use]
    pub fn state(&self) -> GestureState {
        self.state
    }

    pub fn set_suspended(&mut self, suspended: bool) {
        self.suspended = suspended;
    }

    pub fn handle_input(&mut self, input: GestureInput) -> Vec<GestureAction> {
        if self.suspended {
            return Vec::new();
        }
        let ts = input_timestamp(&input);
        if ts < self.recovery_fence_ns {
            return Vec::new();
        }

        let mut actions = Vec::new();
        match input {
            GestureInput::TapDisabled { timestamp_ns } => {
                if matches!(
                    self.state,
                    GestureState::Recording { .. }
                        | GestureState::Locked { .. }
                        | GestureState::FirstTapPressed { .. }
                        | GestureState::SecondTapPressed { .. }
                ) {
                    actions.push(GestureAction::Cancel {
                        via_shortcut: false,
                        timestamp_ns,
                    });
                }
                self.state = GestureState::Dirty {
                    dirty_since_ns: timestamp_ns,
                    neutral_since_ns: None,
                };
                self.first_side_seen_ns = None;
            }
            GestureInput::PhysicalNeutralPoll {
                is_neutral,
                timestamp_ns,
            } => {
                if let GestureState::Dirty {
                    dirty_since_ns,
                    neutral_since_ns,
                } = self.state
                {
                    if is_neutral {
                        match neutral_since_ns {
                            None => {
                                self.state = GestureState::Dirty {
                                    dirty_since_ns,
                                    neutral_since_ns: Some(timestamp_ns),
                                };
                            }
                            Some(since)
                                if timestamp_ns.saturating_sub(since)
                                    >= NEUTRAL_STABILIZATION_NS =>
                            {
                                self.recovery_fence_ns = timestamp_ns;
                                self.first_side_seen_ns = None;
                                self.state = GestureState::Idle {
                                    last_release_ns: None,
                                };
                            }
                            _ => {}
                        }
                    } else {
                        self.state = GestureState::Dirty {
                            dirty_since_ns,
                            neutral_since_ns: None,
                        };
                    }
                }
            }
            GestureInput::MouseDown { timestamp_ns } => match self.state {
                GestureState::Recording { press_ns, .. }
                    if timestamp_ns.saturating_sub(press_ns) < HOLD_DOUBLE_TAP_WINDOW_NS =>
                {
                    actions.push(GestureAction::Discard {
                        cause: "mouse click during 300ms chord guard".into(),
                        timestamp_ns,
                    });
                    self.state = GestureState::Dirty {
                        dirty_since_ns: timestamp_ns,
                        neutral_since_ns: None,
                    };
                }
                GestureState::FirstTapPressed { .. }
                | GestureState::AwaitingSecondTap { .. }
                | GestureState::SecondTapPressed { .. } => {
                    self.state = GestureState::Dirty {
                        dirty_since_ns: timestamp_ns,
                        neutral_since_ns: None,
                    };
                }
                _ => {}
            },
            GestureInput::Tick { timestamp_ns } => match self.state {
                GestureState::AwaitingSecondTap { release_ns }
                    if timestamp_ns.saturating_sub(release_ns) > HOLD_DOUBLE_TAP_WINDOW_NS =>
                {
                    self.state = GestureState::Idle {
                        last_release_ns: None,
                    };
                }
                GestureState::Recording {
                    press_ns,
                    prev_release_ns,
                    chord_breaker_sent,
                } => {
                    if timestamp_ns.saturating_sub(press_ns) >= TAP_DISABLE_WATCHDOG_NS {
                        actions.push(GestureAction::Cancel {
                            via_shortcut: false,
                            timestamp_ns,
                        });
                        self.state = GestureState::Dirty {
                            dirty_since_ns: timestamp_ns,
                            neutral_since_ns: None,
                        };
                    } else if !chord_breaker_sent
                        && self.binding.is_modifier_only()
                        && !self.binding.fn_key
                    {
                        let delay = if self.mode == ShortcutMode::Tap {
                            CHORD_GRACE_NS
                        } else {
                            HOLD_DOUBLE_TAP_WINDOW_NS
                        };
                        if timestamp_ns.saturating_sub(press_ns) >= delay {
                            actions.push(GestureAction::EmitChordBreaker);
                            self.state = GestureState::Recording {
                                press_ns,
                                prev_release_ns,
                                chord_breaker_sent: true,
                            };
                        }
                    }
                }
                _ => {}
            },
            GestureInput::KeyDown {
                key_code,
                modifiers,
                side_mask,
                is_repeat,
                is_raw_hardware,
                timestamp_ns,
            } => {
                if is_raw_hardware {
                    if self.physical_history.len() >= PHYSICAL_KEY_HISTORY_CAP {
                        self.physical_history.pop_front();
                    }
                    self.physical_history.push_back((key_code, timestamp_ns));
                    // Ignore own trigger key_code or own Fn key when binding is modifier-only Fn
                    if self.binding.key_code == Some(key_code)
                        || (self.binding.is_modifier_only()
                            && self.binding.fn_key
                            && key_code == 0xFF)
                    {
                        return actions;
                    }
                    if matches!(self.state, GestureState::Recording { press_ns, .. } if timestamp_ns.saturating_sub(press_ns) < HOLD_DOUBLE_TAP_WINDOW_NS)
                    {
                        actions.push(GestureAction::Discard {
                            cause: "raw hardware key during chord window".into(),
                            timestamp_ns,
                        });
                        self.state = GestureState::Dirty {
                            dirty_since_ns: timestamp_ns,
                            neutral_since_ns: None,
                        };
                    }
                    return actions;
                }

                // Cancel shortcut only active in Tap mode while Recording or Locked
                if self.mode == ShortcutMode::Tap
                    && matches!(
                        self.state,
                        GestureState::Recording { .. } | GestureState::Locked { .. }
                    )
                    && self.cancel_binding.key_code == Some(key_code)
                    && modifiers == binding_mod_mask(&self.cancel_binding)
                {
                    actions.push(GestureAction::Cancel {
                        via_shortcut: true,
                        timestamp_ns,
                    });
                    self.state = GestureState::Dirty {
                        dirty_since_ns: timestamp_ns,
                        neutral_since_ns: None,
                    };
                    return actions;
                }

                // Escape in non-toggle modes does NOT discard
                if key_code == 0x1B && self.mode != ShortcutMode::Tap {
                    return actions;
                }

                if is_repeat {
                    return actions;
                }

                let matches_trigger = self.binding.key_code == Some(key_code)
                    && self.modifiers_match(modifiers, side_mask, timestamp_ns);
                if matches_trigger {
                    self.on_trigger_down(timestamp_ns, &mut actions);
                } else {
                    self.on_unrelated_key(timestamp_ns, &mut actions);
                }
            }
            GestureInput::KeyUp {
                key_code,
                modifiers,
                side_mask,
                timestamp_ns,
            } => {
                if self.binding.key_code == Some(key_code)
                    || (!self.binding.is_modifier_only()
                        && !self.modifiers_match(modifiers, side_mask, timestamp_ns)
                        && matches!(
                            self.state,
                            GestureState::Recording { .. }
                                | GestureState::FirstTapPressed { .. }
                                | GestureState::SecondTapPressed { .. }
                        ))
                {
                    self.on_trigger_up(timestamp_ns, &mut actions);
                }
                if let GestureState::Dirty {
                    dirty_since_ns,
                    neutral_since_ns,
                } = self.state
                {
                    if modifiers == 0 && neutral_since_ns.is_none() {
                        self.state = GestureState::Dirty {
                            dirty_since_ns,
                            neutral_since_ns: Some(timestamp_ns),
                        };
                    }
                }
            }
            GestureInput::ModifierChanged {
                modifiers,
                side_mask,
                timestamp_ns,
            } => {
                if !self.binding.is_modifier_only() {
                    if !self.modifiers_match(modifiers, side_mask, timestamp_ns)
                        && matches!(self.state, GestureState::Recording { .. })
                    {
                        self.on_trigger_up(timestamp_ns, &mut actions);
                    }
                    return actions;
                }

                if modifiers == 0 {
                    self.first_side_seen_ns = None;
                    match self.state {
                        GestureState::Dirty {
                            dirty_since_ns,
                            neutral_since_ns,
                        } => {
                            if neutral_since_ns.is_none() {
                                self.state = GestureState::Dirty {
                                    dirty_since_ns,
                                    neutral_since_ns: Some(timestamp_ns),
                                };
                            } else if let Some(since) = neutral_since_ns {
                                if timestamp_ns.saturating_sub(since) >= NEUTRAL_STABILIZATION_NS {
                                    self.state = GestureState::Idle {
                                        last_release_ns: None,
                                    };
                                }
                            }
                        }
                        GestureState::Recording { .. }
                        | GestureState::FirstTapPressed { .. }
                        | GestureState::SecondTapPressed { .. } => {
                            self.on_trigger_up(timestamp_ns, &mut actions);
                        }
                        _ => {}
                    }
                    return actions;
                }

                if self.modifiers_match(modifiers, side_mask, timestamp_ns) {
                    match self.state {
                        GestureState::Idle { .. }
                        | GestureState::AwaitingSecondTap { .. }
                        | GestureState::Locked { .. } => {
                            self.on_trigger_down(timestamp_ns, &mut actions);
                        }
                        _ => {}
                    }
                } else {
                    let allowed = binding_mod_mask(&self.binding);
                    if (modifiers & !allowed) != 0 {
                        self.on_unrelated_key(timestamp_ns, &mut actions);
                    } else if matches!(self.state, GestureState::Recording { .. }) {
                        self.on_trigger_up(timestamp_ns, &mut actions);
                    }
                }
            }
        }
        actions
    }

    fn on_trigger_down(&mut self, ts: u64, actions: &mut Vec<GestureAction>) {
        match (self.mode, self.state) {
            (_, GestureState::Dirty { .. }) => {}
            (ShortcutMode::DoubleTap, GestureState::Idle { .. }) => {
                self.state = GestureState::FirstTapPressed { press_ns: ts };
            }
            (ShortcutMode::DoubleTap, GestureState::AwaitingSecondTap { release_ns }) => {
                if ts.saturating_sub(release_ns) <= HOLD_DOUBLE_TAP_WINDOW_NS {
                    self.state = GestureState::SecondTapPressed { press_ns: ts };
                } else {
                    self.state = GestureState::FirstTapPressed { press_ns: ts };
                }
            }
            (ShortcutMode::Tap, GestureState::Idle { .. }) => {
                self.state = GestureState::Recording {
                    press_ns: ts,
                    prev_release_ns: None,
                    chord_breaker_sent: false,
                };
                actions.push(GestureAction::Start { timestamp_ns: ts });
            }
            (
                ShortcutMode::Tap | ShortcutMode::HoldOrDoubleTap | ShortcutMode::DoubleTap,
                GestureState::Locked { .. },
            ) => {
                actions.push(GestureAction::Finish { timestamp_ns: ts });
                if self.binding.is_modifier_only() && !self.binding.fn_key {
                    actions.push(GestureAction::EmitChordBreaker);
                }
                self.state = GestureState::Dirty {
                    dirty_since_ns: ts,
                    neutral_since_ns: None,
                };
            }
            (ShortcutMode::Hold, GestureState::Idle { .. }) => {
                self.state = GestureState::Recording {
                    press_ns: ts,
                    prev_release_ns: None,
                    chord_breaker_sent: false,
                };
                actions.push(GestureAction::Start { timestamp_ns: ts });
            }
            (ShortcutMode::HoldOrDoubleTap, GestureState::Idle { last_release_ns }) => {
                let within_double = last_release_ns
                    .is_some_and(|r| ts.saturating_sub(r) <= HOLD_DOUBLE_TAP_WINDOW_NS);
                self.state = GestureState::Recording {
                    press_ns: ts,
                    prev_release_ns: if within_double { last_release_ns } else { None },
                    chord_breaker_sent: false,
                };
                actions.push(GestureAction::Start { timestamp_ns: ts });
            }
            _ => {}
        }
    }

    fn on_trigger_up(&mut self, ts: u64, actions: &mut Vec<GestureAction>) {
        match (self.mode, self.state) {
            (ShortcutMode::DoubleTap, GestureState::FirstTapPressed { press_ns }) => {
                if ts.saturating_sub(press_ns) <= HOLD_DOUBLE_TAP_WINDOW_NS {
                    self.state = GestureState::AwaitingSecondTap { release_ns: ts };
                } else {
                    self.state = GestureState::Idle {
                        last_release_ns: None,
                    };
                }
            }
            (ShortcutMode::DoubleTap, GestureState::SecondTapPressed { .. }) => {
                self.state = GestureState::Locked { locked_at_ns: ts };
                actions.push(GestureAction::Start { timestamp_ns: ts });
            }
            (ShortcutMode::Tap, GestureState::Recording { press_ns, .. }) => {
                if self.tap_or_hold_in_tap_mode
                    && ts.saturating_sub(press_ns) >= HOLD_DOUBLE_TAP_WINDOW_NS
                {
                    actions.push(GestureAction::Finish { timestamp_ns: ts });
                    self.state = GestureState::Idle {
                        last_release_ns: None,
                    };
                } else {
                    self.state = GestureState::Locked { locked_at_ns: ts };
                }
            }
            (ShortcutMode::Hold, GestureState::Recording { press_ns, .. }) => {
                if ts.saturating_sub(press_ns) < HOLD_DOUBLE_TAP_WINDOW_NS {
                    actions.push(GestureAction::Discard {
                        cause: "release < 300ms".into(),
                        timestamp_ns: ts,
                    });
                } else {
                    actions.push(GestureAction::Finish { timestamp_ns: ts });
                }
                self.state = GestureState::Idle {
                    last_release_ns: None,
                };
            }
            (
                ShortcutMode::HoldOrDoubleTap,
                GestureState::Recording {
                    press_ns,
                    prev_release_ns,
                    ..
                },
            ) => {
                if let Some(first_rel) = prev_release_ns {
                    if ts.saturating_sub(first_rel) <= HOLD_DOUBLE_TAP_WINDOW_NS
                        && ts.saturating_sub(press_ns) < HOLD_DOUBLE_TAP_WINDOW_NS
                    {
                        self.state = GestureState::Locked { locked_at_ns: ts };
                        return;
                    }
                }
                if ts.saturating_sub(press_ns) < HOLD_DOUBLE_TAP_WINDOW_NS {
                    actions.push(GestureAction::Discard {
                        cause: "short tap < 300ms".into(),
                        timestamp_ns: ts,
                    });
                    self.state = GestureState::Idle {
                        last_release_ns: Some(ts),
                    };
                } else {
                    actions.push(GestureAction::Finish { timestamp_ns: ts });
                    self.state = GestureState::Idle {
                        last_release_ns: None,
                    };
                }
            }
            _ => {}
        }
    }

    fn on_unrelated_key(&mut self, ts: u64, actions: &mut Vec<GestureAction>) {
        match self.state {
            GestureState::Recording { press_ns, .. }
                if ts.saturating_sub(press_ns) < HOLD_DOUBLE_TAP_WINDOW_NS
                    || (self.mode != ShortcutMode::Tap && self.binding.is_modifier_only()) =>
            {
                actions.push(GestureAction::Discard {
                    cause: "unrelated key or extra modifier chord".into(),
                    timestamp_ns: ts,
                });
                self.state = GestureState::Dirty {
                    dirty_since_ns: ts,
                    neutral_since_ns: None,
                };
            }
            GestureState::FirstTapPressed { .. }
            | GestureState::AwaitingSecondTap { .. }
            | GestureState::SecondTapPressed { .. } => {
                self.state = GestureState::Dirty {
                    dirty_since_ns: ts,
                    neutral_since_ns: None,
                };
            }
            _ => {}
        }
    }

    fn modifiers_match(&mut self, modifiers: u32, side_mask: u32, ts: u64) -> bool {
        let required = binding_mod_mask(&self.binding);
        if (modifiers & required) != required || (modifiers & !required) != 0 {
            return false;
        }
        check_side(
            self.binding.ctrl,
            self.binding.ctrl_side,
            side_mask,
            SIDE_CTRL_L,
            SIDE_CTRL_R,
            &mut self.first_side_seen_ns,
            ts,
        ) && check_side(
            self.binding.alt,
            self.binding.alt_side,
            side_mask,
            SIDE_ALT_L,
            SIDE_ALT_R,
            &mut self.first_side_seen_ns,
            ts,
        ) && check_side(
            self.binding.shift,
            self.binding.shift_side,
            side_mask,
            SIDE_SHIFT_L,
            SIDE_SHIFT_R,
            &mut self.first_side_seen_ns,
            ts,
        ) && check_side(
            self.binding.super_key,
            self.binding.super_side,
            side_mask,
            SIDE_SUPER_L,
            SIDE_SUPER_R,
            &mut self.first_side_seen_ns,
            ts,
        )
    }
}

pub async fn dispatch_chord_breaker(input: &dyn InputAndAccessibility) -> CoreResult<()> {
    input.send_chord_breaker().await?;
    Ok(())
}

fn binding_mod_mask(b: &ShortcutBinding) -> u32 {
    let mut m = 0;
    if b.ctrl {
        m |= MOD_CTRL;
    }
    if b.alt {
        m |= MOD_ALT;
    }
    if b.shift {
        m |= MOD_SHIFT;
    }
    if b.super_key {
        m |= MOD_SUPER;
    }
    if b.fn_key {
        m |= MOD_FN;
    }
    m
}

fn check_side(
    enabled: bool,
    side: ModifierSide,
    side_mask: u32,
    left_bit: u32,
    right_bit: u32,
    first_side_seen_ns: &mut Option<u64>,
    ts: u64,
) -> bool {
    if !enabled {
        return true;
    }
    let has_l = (side_mask & left_bit) != 0;
    let has_r = (side_mask & right_bit) != 0;
    match side {
        ModifierSide::Left => has_l && !has_r,
        ModifierSide::Right => has_r && !has_l,
        ModifierSide::Either => true,
        ModifierSide::Both => {
            if has_l && has_r {
                let ok = match *first_side_seen_ns {
                    Some(first_ts) => ts.saturating_sub(first_ts) <= BOTH_SIDES_CHORD_WINDOW_NS,
                    None => true,
                };
                if ok {
                    *first_side_seen_ns = None;
                }
                ok
            } else {
                if has_l || has_r {
                    first_side_seen_ns.get_or_insert(ts);
                } else {
                    *first_side_seen_ns = None;
                }
                false
            }
        }
    }
}

fn input_timestamp(i: &GestureInput) -> u64 {
    match i {
        GestureInput::ModifierChanged { timestamp_ns, .. }
        | GestureInput::KeyDown { timestamp_ns, .. }
        | GestureInput::KeyUp { timestamp_ns, .. }
        | GestureInput::MouseDown { timestamp_ns }
        | GestureInput::TapDisabled { timestamp_ns }
        | GestureInput::Tick { timestamp_ns }
        | GestureInput::PhysicalNeutralPoll { timestamp_ns, .. } => *timestamp_ns,
    }
}
