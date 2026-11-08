//! Holding ❖ by itself shows the keyboard reference.
//!
//! The compositor is the only one that sees ❖ pressed with nothing else,
//! so the trigger is here; the reference itself is the shell's. Every key
//! goes on exactly as it would have: this watches the seat's own view of
//! the keyboard (the XKB meaning of a key, whichever keyboard typed it) and
//! takes nothing, until the reference is up.

use std::time::{Duration, Instant};

use aizome_comp_core::aizome_ipc::Event;
use aizome_comp_core::input::MODIFIER_KEYS;
use aizome_comp_core::logic::{KeyDecision, KeyEvent};
use aizome_comp_core::timers::TimerId;
use smithay::desktop::{WindowSurfaceType, layer_map_for_output};
use smithay::input::keyboard::keysyms;
use smithay::wayland::keyboard_shortcuts_inhibit::KeyboardShortcutsInhibitorSeat;

use crate::bindings::Mods;
use crate::prelude::*;

/// The reference's layer surface.
pub const NAMESPACE: &str = "aizome-keyboard-reference";

/// How long the shell has to put it up before keys stop waiting for it.
const MAP_WAIT: Duration = Duration::from_millis(500);

/// Where a hold has got to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    /// ❖ is down alone, and the delay is running.
    Pending,
    /// The delay ran out with ❖ still alone.
    Visible,
    /// ❖ is part of something else: nothing shows until it's let go.
    Spoiled,
}

/// What became of a key, as the state machine needs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyInput {
    pub pressed: bool,
    /// The key means Super (through the keymap in force).
    pub is_super: bool,
    /// Super is still down, after this key.
    pub logo_down: bool,
    /// Another key is down besides this one.
    pub others_down: bool,
}

/// What the compositor is to do about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Nothing,
    /// Start the delay; its timer carries this number.
    Arm(u32),
    Disarm,
    Show,
    Hide,
}

/// The hold, apart from the compositor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Machine {
    pub phase: Phase,
    /// Counts the delays started: only the last one's timer counts.
    generation: u32,
}

impl Machine {
    /// A key went down or up. `may_start`: nothing rules a hold out now.
    pub fn key(&mut self, k: KeyInput, may_start: bool) -> Effect {
        let released = !k.pressed && !k.logo_down;
        let (next, effect) = match self.phase {
            Phase::Idle if k.pressed && k.is_super => {
                if may_start && !k.others_down {
                    self.generation = self.generation.wrapping_add(1);
                    (Phase::Pending, Effect::Arm(self.generation))
                } else {
                    (Phase::Spoiled, Effect::Nothing)
                }
            }
            Phase::Idle => (Phase::Idle, Effect::Nothing),
            Phase::Pending if released => (Phase::Idle, Effect::Disarm),
            // A second ❖ (on another keyboard) is still ❖ alone.
            Phase::Pending if k.pressed && !k.is_super => (Phase::Spoiled, Effect::Disarm),
            Phase::Pending => (Phase::Pending, Effect::Nothing),
            Phase::Visible if released => (Phase::Idle, Effect::Hide),
            Phase::Visible => (Phase::Visible, Effect::Nothing),
            Phase::Spoiled if released => (Phase::Idle, Effect::Nothing),
            Phase::Spoiled => (Phase::Spoiled, Effect::Nothing),
        };
        self.phase = next;
        effect
    }

    /// Delay number `generation` ran out.
    pub fn timer(&mut self, generation: u32) -> Effect {
        if self.phase == Phase::Pending && generation == self.generation {
            self.phase = Phase::Visible;
            Effect::Show
        } else {
            Effect::Nothing
        }
    }

    /// Something ended it (the lock, a reload, a keyboard unplugged, the
    /// reference closed by its own keys). ❖ may still be down: it has to
    /// be let go before another hold.
    pub fn cancel(&mut self) -> Effect {
        match self.phase {
            Phase::Pending => {
                self.phase = Phase::Spoiled;
                Effect::Disarm
            }
            Phase::Visible => {
                self.phase = Phase::Spoiled;
                Effect::Hide
            }
            _ => Effect::Nothing,
        }
    }
}

/// The hold, and what it holds of the compositor's.
#[derive(Default)]
pub struct Hold {
    pub machine: Machine,
    timer: Option<TimerId>,
    /// When the reference was asked for.
    shown_at: Option<Instant>,
    /// It has had the keys since then.
    mapped: bool,
    /// The modifiers last told to the reference.
    told: Option<Mods>,
}

fn apply(st: &mut State, effect: Effect) {
    let binding = |st: &mut State, action: &str| {
        st.az.ipc.emit(&Event::Binding { action: action.into(), pointer: None, output: None });
    };
    match effect {
        Effect::Nothing => {}
        Effect::Arm(generation) => {
            let Some(after) = st.az.settings.keys.reference_hold() else { return };
            let timer = st.schedule(after, crate::hooks::TIMER_HOLD | u64::from(generation));
            st.lg.m().hold.timer = timer;
        }
        Effect::Disarm => disarm(st),
        Effect::Show => {
            let h = &mut st.lg.m().hold;
            h.timer = None;
            h.shown_at = Some(Instant::now());
            h.mapped = false;
            binding(st, "keyboard-reference-show");
        }
        Effect::Hide => {
            let h = &mut st.lg.m().hold;
            h.shown_at = None;
            h.mapped = false;
            binding(st, "keyboard-reference-hide");
        }
    }
}

fn disarm(st: &mut State) {
    if let Some(t) = st.lg.m().hold.timer.take() {
        st.cancel_timer(t);
    }
}

/// A key on its way through; it goes on whatever happens here.
pub fn observe(st: &mut State, ev: &KeyEvent<'_>) {
    let is_super = ev.syms.iter().any(|s| matches!(s.raw(), keysyms::KEY_Super_L | keysyms::KEY_Super_R));
    let others_down =
        st.az.seat.get_keyboard().is_some_and(|k| k.pressed_keys().into_iter().any(|code| code != ev.keycode));
    let input = KeyInput { pressed: ev.pressed, is_super, logo_down: ev.mods.logo, others_down };
    let may_start = may_start(st);
    let effect = st.lg.m().hold.machine.key(input, may_start);
    apply(st, effect);
    // What the shell can't hear for itself.
    let held = Mods::from_state(&ev.mods);
    if reference_has_keys(st) {
        if st.lg.r().hold.told != Some(held) {
            st.lg.m().hold.told = Some(held);
            st.az.ipc.emit(&Event::ReferenceModifiers {
                ctrl: held.ctrl,
                alt: held.alt,
                shift: held.shift,
                logo: held.logo,
            });
        }
    } else {
        st.lg.m().hold.told = None;
    }
}

/// Whether ❖ may start a hold now: not over the lock, an overlay, a menu,
/// a surface keeping the keys, or a client that asked for every key (a VM,
/// a remote desktop).
fn may_start(st: &State) -> bool {
    let inhibited = st
        .az
        .seat
        .get_keyboard()
        .and_then(|k| k.current_focus())
        .and_then(|f| st.az.seat.keyboard_shortcuts_inhibitor_for_surface(&f.0))
        .is_some_and(|i| i.is_active());
    st.az.settings.keys.reference_hold().is_some()
        && !st.az.lock.is_locked()
        && !st.lg.r().overlays.any()
        && !inhibited
        && st.az.exclusive_keyboard_target().is_none()
        && !st.az.popup_grab.as_ref().is_some_and(|g| g.live())
}

/// What a pressed key does while the reference shows; `None`: it isn't
/// showing, or the shell has closed it.
pub fn decide(st: &mut State, ev: &KeyEvent<'_>) -> Option<KeyDecision> {
    if !ev.pressed || st.lg.r().hold.machine.phase != Phase::Visible {
        return None;
    }
    if reference_has_keys(st) {
        st.lg.m().hold.mapped = true;
        return Some(KeyDecision::Forward);
    }
    let h = st.lg.r();
    let waited = h.hold.shown_at.is_none_or(|t| t.elapsed() >= MAP_WAIT);
    if h.hold.mapped || waited {
        // It closed (Escape), or never came: ❖ goes back to being ❖.
        cancel(st);
        return None;
    }
    // Not up yet: a key typed at it mustn't reach the app behind it.
    let modifier = MODIFIER_KEYS.contains(&(ev.keycode.raw() - 8));
    Some(if modifier { KeyDecision::Forward } else { KeyDecision::Swallow })
}

/// Whether the reference's surface has the keyboard.
fn reference_has_keys(st: &State) -> bool {
    let Some(focus) = st.az.seat.get_keyboard().and_then(|k| k.current_focus()) else { return false };
    st.az.outputs.iter().any(|o| {
        layer_map_for_output(o)
            .layer_for_surface(&focus.0, WindowSurfaceType::ALL)
            .is_some_and(|l| l.namespace() == NAMESPACE)
    })
}

/// The delay ran out.
pub fn timer(st: &mut State, generation: u32) {
    let effect = st.lg.m().hold.machine.timer(generation);
    apply(st, effect);
}

/// Ends a hold, wherever it had got to.
pub fn cancel(st: &mut State) {
    let effect = st.lg.m().hold.machine.cancel();
    apply(st, effect);
}

/// A button went down: ❖ is part of a click (❖-right-click). The reference,
/// once up, is left alone.
pub fn pointer_pressed(st: &mut State) {
    if st.lg.r().hold.machine.phase == Phase::Pending {
        cancel(st);
    }
}

/// The session locked: no reference over the prompt.
pub fn close_for_lock(st: &mut State) {
    if st.az.lock.is_locked() {
        cancel(st);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUPER_DOWN: KeyInput = KeyInput { pressed: true, is_super: true, logo_down: true, others_down: false };
    const SUPER_UP: KeyInput = KeyInput { pressed: false, is_super: true, logo_down: false, others_down: false };
    const OTHER_DOWN: KeyInput = KeyInput { pressed: true, is_super: false, logo_down: true, others_down: true };
    const OTHER_UP: KeyInput = KeyInput { pressed: false, is_super: false, logo_down: true, others_down: true };

    fn armed() -> (Machine, u32) {
        let mut m = Machine::default();
        let Effect::Arm(generation) = m.key(SUPER_DOWN, true) else { panic!("not armed") };
        (m, generation)
    }

    fn showing() -> Machine {
        let (mut m, generation) = armed();
        assert_eq!(m.timer(generation), Effect::Show);
        m
    }

    #[test]
    fn a_tap_shows_nothing() {
        let (mut m, generation) = armed();
        assert_eq!(m.key(SUPER_UP, true), Effect::Disarm);
        assert_eq!(m.phase, Phase::Idle);
        assert_eq!(m.timer(generation), Effect::Nothing, "a timer that lost the race");
    }

    #[test]
    fn holding_shows_and_letting_go_hides() {
        let mut m = showing();
        assert_eq!(m.phase, Phase::Visible);
        assert_eq!(m.key(SUPER_UP, true), Effect::Hide);
        assert_eq!(m.phase, Phase::Idle);
    }

    #[test]
    fn a_chord_is_never_a_hold() {
        let (mut m, generation) = armed();
        assert_eq!(m.key(OTHER_DOWN, true), Effect::Disarm, "❖Space, ❖Tab, ❖⇧…");
        assert_eq!(m.timer(generation), Effect::Nothing);
        assert_eq!(m.key(OTHER_UP, true), Effect::Nothing);
        assert_eq!(m.phase, Phase::Spoiled, "❖ still down after the chord doesn't start again");
        assert_eq!(m.key(SUPER_UP, true), Effect::Nothing);
        assert!(matches!(m.key(SUPER_DOWN, true), Effect::Arm(_)), "the next hold counts");
    }

    #[test]
    fn super_pressed_with_another_key_down_is_a_chord() {
        let mut m = Machine::default();
        assert_eq!(m.key(KeyInput { others_down: true, ..SUPER_DOWN }, true), Effect::Nothing);
        assert_eq!(m.phase, Phase::Spoiled);
    }

    #[test]
    fn nothing_starts_where_it_may_not() {
        let mut m = Machine::default();
        assert_eq!(m.key(SUPER_DOWN, false), Effect::Nothing);
        assert_eq!(m.phase, Phase::Spoiled);
    }

    #[test]
    fn a_repeated_press_changes_nothing() {
        let (mut m, generation) = armed();
        assert_eq!(m.key(SUPER_DOWN, true), Effect::Nothing);
        assert_eq!(m.timer(generation), Effect::Show, "the first delay still counts");
        assert_eq!(m.key(SUPER_DOWN, true), Effect::Nothing, "and no second Show");
    }

    #[test]
    fn two_supers_on_two_keyboards_are_one_hold() {
        let mut m = showing();
        assert_eq!(m.key(SUPER_DOWN, true), Effect::Nothing);
        assert_eq!(m.key(KeyInput { logo_down: true, ..SUPER_UP }, true), Effect::Nothing, "the other is still down");
        assert_eq!(m.phase, Phase::Visible);
        assert_eq!(m.key(SUPER_UP, true), Effect::Hide);
    }

    #[test]
    fn keys_after_it_shows_leave_it_up() {
        let mut m = showing();
        assert_eq!(m.key(OTHER_DOWN, true), Effect::Nothing);
        assert_eq!(m.phase, Phase::Visible);
    }

    #[test]
    fn cancelling_needs_super_let_go_first() {
        let mut m = showing();
        assert_eq!(m.cancel(), Effect::Hide);
        assert_eq!(m.phase, Phase::Spoiled);
        assert_eq!(m.cancel(), Effect::Nothing, "once");
        assert_eq!(m.key(SUPER_UP, true), Effect::Nothing);
        assert_eq!(m.phase, Phase::Idle);
        let (mut m, generation) = armed();
        assert_eq!(m.cancel(), Effect::Disarm);
        assert_eq!(m.timer(generation), Effect::Nothing);
    }
}
