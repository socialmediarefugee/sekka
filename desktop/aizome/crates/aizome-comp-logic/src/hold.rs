//! A modifier held by itself shows the keyboard reference, and pressed
//! twice by itself shows it to stay. Which modifier for each is in the
//! settings; ❖ for both unless they say otherwise.
//!
//! The compositor is the only one that sees a modifier pressed with nothing
//! else (a client hears it only with keyboard focus, and no key says when
//! a chord is over),
//! so the trigger is here; the reference itself is the shell's. Every key
//! goes on exactly as it would have: this watches the seat's own view of
//! the keyboard (the XKB meaning of a key, whichever keyboard typed it) and
//! takes nothing, until the reference is up.

use std::time::{Duration, Instant};

use aizome_comp_core::aizome_config::ReferenceKey;
use aizome_comp_core::aizome_ipc::Event;
use aizome_comp_core::input::MODIFIER_KEYS;
use aizome_comp_core::logic::{KeyDecision, KeyEvent};
use aizome_comp_core::timers::TimerId;
use smithay::desktop::{WindowSurfaceType, layer_map_for_output};
use smithay::input::keyboard::{Keysym, ModifiersState, keysyms};
use smithay::wayland::keyboard_shortcuts_inhibit::KeyboardShortcutsInhibitorSeat;

use crate::bindings::Mods;
use crate::prelude::*;

/// The reference's layer surface.
pub const NAMESPACE: &str = "aizome-keyboard-reference";

/// How long the shell has to put it up before keys stop waiting for it.
const MAP_WAIT: Duration = Duration::from_millis(500);

/// How long each part of a double press may take: the first press, the
/// gap, the second press.
const DOUBLE_WINDOW: Duration = Duration::from_millis(300);

/// Where a hold has got to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    /// The modifier is down alone, and the delay is running.
    Pending,
    /// The delay ran out with the modifier still alone.
    Visible,
    /// The modifier is part of something else: nothing shows until it's
    /// let go.
    Spoiled,
}

/// What became of a key, as the state machine needs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyInput {
    pub pressed: bool,
    /// The key means the trigger (through the keymap in force).
    pub is_trigger: bool,
    /// The trigger is still down, after this key.
    pub trigger_down: bool,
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
        let released = !k.pressed && !k.trigger_down;
        let (next, effect) = match self.phase {
            Phase::Idle if k.pressed && k.is_trigger => {
                if may_start && !k.others_down {
                    self.generation = self.generation.wrapping_add(1);
                    (Phase::Pending, Effect::Arm(self.generation))
                } else {
                    (Phase::Spoiled, Effect::Nothing)
                }
            }
            Phase::Idle => (Phase::Idle, Effect::Nothing),
            Phase::Pending if released => (Phase::Idle, Effect::Disarm),
            // The same modifier again (the other side, another keyboard) is
            // still that modifier alone.
            Phase::Pending if k.pressed && !k.is_trigger => (Phase::Spoiled, Effect::Disarm),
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
    /// reference closed by its own keys). The modifier may still be down: it has to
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

/// A key on the way to being a double press.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Press {
    #[default]
    None,
    FirstDown(Instant),
    Released(Instant),
    SecondDown(Instant),
}

/// Two quick presses of a modifier with nothing else: it counts when the
/// second is let go, so a press that turns into a chord or a hold isn't one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DoublePress {
    press: Press,
}

impl DoublePress {
    /// A key went down or up; true when that made a double press. `input`
    /// says of this gesture's modifier what [`Machine::key`]'s does of its.
    pub fn key(&mut self, input: KeyInput, may_start: bool, now: Instant) -> bool {
        let quick = |since: Instant| now.duration_since(since) <= DOUBLE_WINDOW;
        let alone = input.is_trigger && !input.others_down;
        let (next, fired) = match (self.press, input.pressed) {
            (Press::None, true) if alone && may_start => (Press::FirstDown(now), false),
            (Press::FirstDown(at), false) if input.is_trigger && !input.trigger_down && quick(at) => {
                (Press::Released(now), false)
            }
            (Press::Released(at), true) if alone && may_start && quick(at) => (Press::SecondDown(now), false),
            // Too slow to be the second: it may be the first of another.
            (Press::Released(_), true) if alone && may_start => (Press::FirstDown(now), false),
            (Press::SecondDown(at), false) if input.is_trigger && !input.trigger_down => (Press::None, quick(at)),
            // The other Shift, say, let go while this one's down.
            (p @ (Press::FirstDown(_) | Press::SecondDown(_)), false) if input.trigger_down => (p, false),
            (p @ Press::Released(_), false) => (p, false),
            (p @ (Press::FirstDown(_) | Press::SecondDown(_)), true) if input.is_trigger && !input.others_down => {
                (p, false)
            }
            _ => (Press::None, false),
        };
        self.press = next;
        fired
    }

    /// Whatever it was, it wasn't a double press.
    pub fn cancel(&mut self) {
        self.press = Press::None;
    }
}

/// The hold, and what it holds of the compositor's.
#[derive(Default)]
pub struct Hold {
    pub machine: Machine,
    pub double: DoublePress,
    timer: Option<TimerId>,
    /// When the reference was asked for.
    shown_at: Option<Instant>,
    /// It has had the keys since then.
    mapped: bool,
    /// The modifiers last told to the reference.
    told: Option<Mods>,
}

/// Carries out what the state machine decided: the timer, and telling the
/// shell. The machine itself touches nothing, so its tests need no compositor.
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
            h.double.cancel();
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

/// Stops the delay, if it's running.
fn disarm(st: &mut State) {
    if let Some(t) = st.lg.m().hold.timer.take() {
        st.cancel_timer(t);
    }
}

/// A key on its way through; it goes on whatever happens here.
pub fn observe(st: &mut State, ev: &KeyEvent<'_>) {
    let others_down =
        st.az.seat.get_keyboard().is_some_and(|k| k.pressed_keys().into_iter().any(|code| code != ev.keycode));
    let input = |key: ReferenceKey| KeyInput {
        pressed: ev.pressed,
        is_trigger: means(key, ev.syms),
        trigger_down: is_down(key, &ev.mods),
        others_down,
    };
    let (hold_key, double_key) = (st.az.settings.keys.hold_modifier(), st.az.settings.keys.double_modifier());
    let free = may_start(st);
    let effect = st.lg.m().hold.machine.key(input(hold_key), free && hold_key != ReferenceKey::Off);
    apply(st, effect);
    // A double press may close it again, once it has the keys.
    let may_double = double_key != ReferenceKey::Off && (free || reference_has_keys(st));
    if st.lg.m().hold.double.key(input(double_key), may_double, Instant::now()) {
        st.az.ipc.emit(&Event::Binding { action: "keyboard-reference".into(), pointer: None, output: None });
    }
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

/// Whether a key means this modifier, through the keymap in force.
fn means(key: ReferenceKey, syms: &[Keysym]) -> bool {
    let (left, right) = match key {
        ReferenceKey::Off => return false,
        ReferenceKey::Super => (keysyms::KEY_Super_L, keysyms::KEY_Super_R),
        ReferenceKey::Ctrl => (keysyms::KEY_Control_L, keysyms::KEY_Control_R),
        ReferenceKey::Alt => (keysyms::KEY_Alt_L, keysyms::KEY_Alt_R),
        ReferenceKey::Shift => (keysyms::KEY_Shift_L, keysyms::KEY_Shift_R),
    };
    syms.iter().any(|s| s.raw() == left || s.raw() == right)
}

/// Whether this modifier is down.
fn is_down(key: ReferenceKey, mods: &ModifiersState) -> bool {
    match key {
        ReferenceKey::Off => false,
        ReferenceKey::Super => mods.logo,
        ReferenceKey::Ctrl => mods.ctrl,
        ReferenceKey::Alt => mods.alt,
        ReferenceKey::Shift => mods.shift,
    }
}

/// Whether a modifier may start a gesture now: not over the lock, an overlay, a menu,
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
        // It closed (Escape), or never came: the modifier goes back to
        // being only that.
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
    st.lg.m().hold.double.cancel();
    let effect = st.lg.m().hold.machine.cancel();
    apply(st, effect);
}

/// A button went down: the modifier is part of a click (❖-right-click), so
/// no gesture is under way. The reference, once up, is left alone.
pub fn pointer_pressed(st: &mut State) {
    st.lg.m().hold.double.cancel();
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

    const TRIGGER_DOWN: KeyInput = KeyInput { pressed: true, is_trigger: true, trigger_down: true, others_down: false };
    const TRIGGER_UP: KeyInput = KeyInput { pressed: false, is_trigger: true, trigger_down: false, others_down: false };
    const OTHER_DOWN: KeyInput = KeyInput { pressed: true, is_trigger: false, trigger_down: true, others_down: true };
    const OTHER_UP: KeyInput = KeyInput { pressed: false, is_trigger: false, trigger_down: true, others_down: true };

    fn armed() -> (Machine, u32) {
        let mut m = Machine::default();
        let Effect::Arm(generation) = m.key(TRIGGER_DOWN, true) else { panic!("not armed") };
        (m, generation)
    }

    fn showing() -> Machine {
        let (mut m, generation) = armed();
        assert_eq!(m.timer(generation), Effect::Show);
        m
    }

    fn press(d: &mut DoublePress, input: KeyInput, at: Instant) -> bool {
        d.key(input, true, at)
    }

    /// Two presses, each `held` long, `gap` apart; whether they counted.
    fn twice(held: u64, gap: u64) -> bool {
        let ms = |n: u64| Duration::from_millis(n);
        let t = Instant::now();
        let mut d = DoublePress::default();
        assert!(!press(&mut d, TRIGGER_DOWN, t));
        assert!(!press(&mut d, TRIGGER_UP, t + ms(held)));
        assert!(!press(&mut d, TRIGGER_DOWN, t + ms(held + gap)));
        press(&mut d, TRIGGER_UP, t + ms(held + gap + held))
    }

    #[test]
    fn two_quick_presses_count_and_slow_ones_dont() {
        assert!(twice(60, 100));
        assert!(!twice(60, 500), "too far apart");
        assert!(!twice(500, 60), "held too long");
    }

    #[test]
    fn a_slow_second_press_can_begin_another() {
        let ms = |n: u64| Duration::from_millis(n);
        let t = Instant::now();
        let mut d = DoublePress::default();
        press(&mut d, TRIGGER_DOWN, t);
        press(&mut d, TRIGGER_UP, t + ms(50));
        press(&mut d, TRIGGER_DOWN, t + ms(900));
        press(&mut d, TRIGGER_UP, t + ms(950));
        press(&mut d, TRIGGER_DOWN, t + ms(1000));
        assert!(press(&mut d, TRIGGER_UP, t + ms(1050)));
    }

    #[test]
    fn anything_between_the_presses_spoils_it() {
        let t = Instant::now();
        let mut d = DoublePress::default();
        press(&mut d, TRIGGER_DOWN, t);
        press(&mut d, TRIGGER_UP, t);
        let other = KeyInput { pressed: true, is_trigger: false, trigger_down: false, others_down: false };
        press(&mut d, other, t);
        press(&mut d, TRIGGER_DOWN, t);
        assert!(!press(&mut d, TRIGGER_UP, t), "a key typed between");
        let mut d = DoublePress::default();
        press(&mut d, TRIGGER_DOWN, t);
        press(&mut d, OTHER_DOWN, t);
        press(&mut d, TRIGGER_UP, t);
        press(&mut d, TRIGGER_DOWN, t);
        assert!(!press(&mut d, TRIGGER_UP, t), "a chord isn't a press");
        let mut d = DoublePress::default();
        press(&mut d, TRIGGER_DOWN, t);
        press(&mut d, TRIGGER_UP, t);
        d.cancel();
        press(&mut d, TRIGGER_DOWN, t);
        assert!(!press(&mut d, TRIGGER_UP, t), "a click between");
    }

    #[test]
    fn where_it_may_not_start_it_doesnt() {
        let t = Instant::now();
        let mut d = DoublePress::default();
        for input in [TRIGGER_DOWN, TRIGGER_UP, TRIGGER_DOWN, TRIGGER_UP] {
            assert!(!d.key(input, false, t));
        }
    }

    #[test]
    fn a_tap_shows_nothing() {
        let (mut m, generation) = armed();
        assert_eq!(m.key(TRIGGER_UP, true), Effect::Disarm);
        assert_eq!(m.phase, Phase::Idle);
        assert_eq!(m.timer(generation), Effect::Nothing, "a timer that lost the race");
    }

    #[test]
    fn holding_shows_and_letting_go_hides() {
        let mut m = showing();
        assert_eq!(m.phase, Phase::Visible);
        assert_eq!(m.key(TRIGGER_UP, true), Effect::Hide);
        assert_eq!(m.phase, Phase::Idle);
    }

    #[test]
    fn a_chord_is_never_a_hold() {
        let (mut m, generation) = armed();
        assert_eq!(m.key(OTHER_DOWN, true), Effect::Disarm, "❖Space, ❖Tab, ❖⇧…");
        assert_eq!(m.timer(generation), Effect::Nothing);
        assert_eq!(m.key(OTHER_UP, true), Effect::Nothing);
        assert_eq!(m.phase, Phase::Spoiled, "❖ still down after the chord doesn't start again");
        assert_eq!(m.key(TRIGGER_UP, true), Effect::Nothing);
        assert!(matches!(m.key(TRIGGER_DOWN, true), Effect::Arm(_)), "the next hold counts");
    }

    #[test]
    fn super_pressed_with_another_key_down_is_a_chord() {
        let mut m = Machine::default();
        assert_eq!(m.key(KeyInput { others_down: true, ..TRIGGER_DOWN }, true), Effect::Nothing);
        assert_eq!(m.phase, Phase::Spoiled);
    }

    #[test]
    fn nothing_starts_where_it_may_not() {
        let mut m = Machine::default();
        assert_eq!(m.key(TRIGGER_DOWN, false), Effect::Nothing);
        assert_eq!(m.phase, Phase::Spoiled);
    }

    #[test]
    fn a_repeated_press_changes_nothing() {
        let (mut m, generation) = armed();
        assert_eq!(m.key(TRIGGER_DOWN, true), Effect::Nothing);
        assert_eq!(m.timer(generation), Effect::Show, "the first delay still counts");
        assert_eq!(m.key(TRIGGER_DOWN, true), Effect::Nothing, "and no second Show");
    }

    #[test]
    fn two_supers_on_two_keyboards_are_one_hold() {
        let mut m = showing();
        assert_eq!(m.key(TRIGGER_DOWN, true), Effect::Nothing);
        assert_eq!(
            m.key(KeyInput { trigger_down: true, ..TRIGGER_UP }, true),
            Effect::Nothing,
            "the other is still down"
        );
        assert_eq!(m.phase, Phase::Visible);
        assert_eq!(m.key(TRIGGER_UP, true), Effect::Hide);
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
        assert_eq!(m.key(TRIGGER_UP, true), Effect::Nothing);
        assert_eq!(m.phase, Phase::Idle);
        let (mut m, generation) = armed();
        assert_eq!(m.cancel(), Effect::Disarm);
        assert_eq!(m.timer(generation), Effect::Nothing);
    }
}
