//! The keyboard reference's trigger, on a headless compositor: ❖ held
//! alone shows it, and every other use of ❖ goes on as before. A stand-in
//! layer surface plays the shell's part.

mod common;

use std::time::Duration;

use aizome_ipc::{Event, Events, KeyBinding, Request, Response, Synthetic};
use common::layer::*;
use common::*;

/// With no XKB options, so ❖ is the key these tests press whatever the
/// machine running them swaps (`XKB_DEFAULT_OPTIONS` is inherited).
const HOLD: &str =
    "[appearance]\neffects = \"austere\"\n[input.keyboard]\noptions = \"\"\n[keys]\nreference_hold_ms = 150\n";
/// Well past the delay.
const PAST: Duration = Duration::from_millis(450);
const KEY_A: u32 = 30;
const KEY_S: u32 = 31;
const KEY_SUPER: u32 = 125;

fn key(c: &Compositor, key: &str, pressed: bool) {
    c.ok(Request::Synthesize { events: vec![Synthetic::Key { key: key.into(), pressed }] });
}

fn chord(c: &Compositor, keys: &str) {
    c.ok(Request::Synthesize { events: vec![Synthetic::Chord { keys: keys.into() }] });
}

fn listen(c: &Compositor) -> Events {
    let events = aizome_ipc::Client::connect_to(&c.ipc).unwrap().events().unwrap();
    events.stream().set_read_timeout(Some(Duration::from_millis(1500))).unwrap();
    events
}

/// The next reference binding, if one comes in time.
fn next(events: &mut Events) -> Option<String> {
    events.by_ref().find_map(|e| match e {
        Ok(Event::Binding { action, .. }) if action.starts_with("keyboard-reference") => Some(action),
        Ok(_) => None,
        Err(e) => panic!("{e}"),
    })
}

/// Nothing about the reference came in `PAST`.
fn none_yet(events: &mut Events) {
    events.stream().set_read_timeout(Some(PAST)).unwrap();
    let got = events.by_ref().find_map(|e| match e {
        Ok(Event::Binding { action, .. }) if action.starts_with("keyboard-reference") => Some(Some(action)),
        Ok(_) => None,
        Err(_) => Some(None),
    });
    events.stream().set_read_timeout(Some(Duration::from_millis(1500))).unwrap();
    assert_eq!(got.flatten(), None);
}

fn app(c: &Compositor) -> TestClient {
    let a = c.client(Spec::new("org.aizome.Test", 0x2222cc));
    c.wait_window("org.aizome.Test");
    a.wait_seen("keyboard focus", |s| s.keyboard_focus);
    a
}

fn start() -> Compositor {
    Compositor::start(Options { settings: HOLD, ..Default::default() })
}

fn bindings(c: &Compositor) -> Vec<KeyBinding> {
    let Response::KeyBindings { bindings } = c.request(Request::KeyBindings) else { panic!("no bindings") };
    bindings
}

#[test]
fn a_tap_shows_nothing_and_stays_the_apps() {
    let c = start();
    let a = app(&c);
    let mut events = listen(&c);
    key(&c, "super", true);
    key(&c, "super", false);
    none_yet(&mut events);
    let s = a.seen();
    assert!(s.keys.iter().any(|(k, _)| *k == KEY_SUPER), "the app heard ❖: {:?}", s.keys);
    a.wait_seen("❖ let go", |s| s.mods & 64 == 0);
}

#[test]
fn holding_shows_and_letting_go_hides() {
    let c = start();
    let _a = app(&c);
    let mut events = listen(&c);
    key(&c, "super", true);
    assert_eq!(next(&mut events).as_deref(), Some("keyboard-reference-show"));
    key(&c, "super", false);
    assert_eq!(next(&mut events).as_deref(), Some("keyboard-reference-hide"));
}

#[test]
fn chords_with_super_are_never_a_hold() {
    let c = start();
    let a = app(&c);
    let mut events = listen(&c);
    // ❖Space, as ever: the palette.
    chord(&c, "super+space");
    let palette = events.by_ref().find_map(|e| match e {
        Ok(Event::Binding { action, .. }) => Some(action),
        Ok(_) => None,
        Err(e) => panic!("{e}"),
    });
    assert_eq!(palette.as_deref(), Some("palette"));
    // A chord with ❖ still down afterwards shows nothing, however long.
    key(&c, "super", true);
    tap(&c, "a");
    none_yet(&mut events);
    key(&c, "super", false);
    let s = a.wait_seen("❖A in the app", |s| s.keys.iter().any(|(k, _)| *k == KEY_A));
    let (_, mods) = s.keys.iter().find(|(k, _)| *k == KEY_A).unwrap();
    assert_eq!(*mods & 64, 64, "a kit app keeps ❖: {mods:#x}");
    // ❖ pressed with Shift already down is a chord too.
    key(&c, "shift", true);
    key(&c, "super", true);
    none_yet(&mut events);
    key(&c, "super", false);
    key(&c, "shift", false);
}

#[test]
fn a_click_with_super_is_never_a_hold() {
    let c = start();
    let _a = app(&c);
    let mut events = listen(&c);
    key(&c, "super", true);
    c.ok(Request::Synthesize { events: vec![Synthetic::Click { button: "right".into() }] });
    none_yet(&mut events);
    key(&c, "super", false);
}

#[test]
fn a_zero_delay_turns_the_hold_off() {
    let c = Compositor::start(Options {
        settings: "[input.keyboard]\noptions = \"\"\n[keys]\nreference_hold_ms = 0\n",
        ..Default::default()
    });
    let _a = app(&c);
    let mut events = listen(&c);
    key(&c, "super", true);
    none_yet(&mut events);
    key(&c, "super", false);
}

#[test]
fn keys_go_to_the_reference_and_never_the_app_behind() {
    let c = start();
    let a = app(&c);
    let shell = ShellClient::spawn(&c);
    let mut events = listen(&c);
    key(&c, "super", true);
    assert_eq!(next(&mut events).as_deref(), Some("keyboard-reference-show"));
    // Before the surface is up, a key mustn't reach the app either.
    tap(&c, "s");
    shell.layer(LayerSpec::new("aizome-keyboard-reference", Layer::Overlay, KeyboardInteractivity::Exclusive));
    shell.wait("the keyboard", |s| s.focus.as_deref() == Some("aizome-keyboard-reference"));
    tap(&c, "a");
    shell.wait("A", |s| s.keys_to("aizome-keyboard-reference").contains(&KEY_A));
    // No binding runs meanwhile: ❖M isn't Minimise while it shows.
    tap(&c, "m");
    shell.wait("M", |s| s.keys_to("aizome-keyboard-reference").contains(&50));
    assert!(!c.window("org.aizome.Test").unwrap().minimised);
    let s = a.seen();
    assert!(
        !s.keys.iter().any(|(k, _)| *k == KEY_A || *k == KEY_S || *k == 50),
        "a key reached the app behind it: {:?}",
        s.keys
    );
    key(&c, "super", false);
    assert_eq!(next(&mut events).as_deref(), Some("keyboard-reference-hide"));
    // The shell takes it down, and the app has the keyboard again.
    shell.send(ShellCmd::Destroy("aizome-keyboard-reference"));
    a.wait_seen("the keyboard back", |s| s.keyboard_focus);
    chord(&c, "super+a");
    a.wait_seen("❖A in the app", |s| s.keys.iter().any(|(k, _)| *k == KEY_A));
}

#[test]
fn modifiers_are_told_only_while_the_reference_has_the_keys() {
    let c = start();
    let _a = app(&c);
    let shell = ShellClient::spawn(&c);
    let mut events = listen(&c);
    let mods = |events: &mut Events| {
        events
            .by_ref()
            .find_map(|e| match e {
                Ok(Event::ReferenceModifiers { ctrl, alt, shift, logo }) => Some(Some((ctrl, alt, shift, logo))),
                Ok(_) => None,
                Err(_) => Some(None),
            })
            .flatten()
    };
    key(&c, "super", true);
    assert_eq!(next(&mut events).as_deref(), Some("keyboard-reference-show"));
    shell.layer(LayerSpec::new("aizome-keyboard-reference", Layer::Overlay, KeyboardInteractivity::Exclusive));
    shell.wait("the keyboard", |s| s.focus.as_deref() == Some("aizome-keyboard-reference"));
    key(&c, "shift", true);
    assert_eq!(mods(&mut events), Some((false, false, true, true)));
    key(&c, "shift", false);
    assert_eq!(mods(&mut events), Some((false, false, false, true)));
    key(&c, "super", false);
    assert_eq!(mods(&mut events), Some((false, false, false, false)));
    shell.send(ShellCmd::Destroy("aizome-keyboard-reference"));
    c.settle();
    key(&c, "shift", true);
    key(&c, "shift", false);
    events.stream().set_read_timeout(Some(PAST)).unwrap();
    assert_eq!(mods(&mut events), None, "no one's modifiers but the reference's");
}

#[test]
fn escape_closing_it_gives_super_back_after_it_is_let_go() {
    let c = start();
    let a = app(&c);
    let shell = ShellClient::spawn(&c);
    let mut events = listen(&c);
    key(&c, "super", true);
    assert_eq!(next(&mut events).as_deref(), Some("keyboard-reference-show"));
    shell.layer(LayerSpec::new("aizome-keyboard-reference", Layer::Overlay, KeyboardInteractivity::Exclusive));
    shell.wait("the keyboard", |s| s.focus.as_deref() == Some("aizome-keyboard-reference"));
    tap(&c, "escape");
    shell.wait("Escape", |s| s.keys_to("aizome-keyboard-reference").contains(&1));
    shell.send(ShellCmd::Destroy("aizome-keyboard-reference"));
    a.wait_seen("the keyboard back", |s| s.keyboard_focus);
    // ❖ still down, the surface gone: the next chord is the app's again.
    tap(&c, "a");
    a.wait_seen("❖A in the app", |s| s.keys.iter().any(|(k, _)| *k == KEY_A));
    assert_eq!(next(&mut events).as_deref(), Some("keyboard-reference-hide"));
    key(&c, "super", false);
    none_yet(&mut events);
    // And the next hold counts.
    key(&c, "super", true);
    assert_eq!(next(&mut events).as_deref(), Some("keyboard-reference-show"));
    key(&c, "super", false);
}

#[test]
fn another_keyboard_and_a_lost_keyboard() {
    let c = start();
    let _a = app(&c);
    let synth = |e| c.ok(Request::Synthesize { events: vec![e] });
    for (name, id) in [("One", "046d:c31c"), ("Two", "05ac:029c")] {
        synth(Synthetic::PlugKeyboard { name: name.into(), id: id.into(), bus: aizome_ipc::KeyboardBus::Usb });
    }
    let on = |keyboard: &str, key: &str, pressed: bool| Synthetic::KeyOn {
        keyboard: keyboard.into(),
        key: key.into(),
        pressed,
    };
    let mut events = listen(&c);
    // A key held on one keyboard makes ❖ on the other a chord.
    synth(on("One", "a", true));
    synth(on("Two", "super", true));
    none_yet(&mut events);
    synth(on("Two", "super", false));
    synth(on("One", "a", false));
    // ❖ held on both is one hold, over when both are let go.
    synth(on("One", "super", true));
    assert_eq!(next(&mut events).as_deref(), Some("keyboard-reference-show"));
    synth(on("Two", "super", true));
    synth(on("One", "super", false));
    none_yet(&mut events);
    synth(on("Two", "super", false));
    assert_eq!(next(&mut events).as_deref(), Some("keyboard-reference-hide"));
    // Unplugged while it shows: it goes, with no release to wait for.
    synth(on("One", "super", true));
    assert_eq!(next(&mut events).as_deref(), Some("keyboard-reference-show"));
    synth(Synthetic::UnplugKeyboard { name: "One".into() });
    assert_eq!(next(&mut events).as_deref(), Some("keyboard-reference-hide"));
}

#[test]
fn the_list_is_what_is_in_force_now() {
    let settings = "[keys.bindings]\n\"Super+Return\" = \"spawn kitty\"\n\"Super+M\" = \"none\"\n\"Ctrl+Super+R\" = \"overview\"\n";
    let c = Compositor::start(Options { settings, ..Default::default() });
    let list = bindings(&c);
    let on = |list: &[KeyBinding], key: &str, ctrl: bool| {
        list.iter().find(|b| b.key == key && b.logo && b.ctrl == ctrl && !b.alt && !b.shift).map(|b| b.action.clone())
    };
    assert_eq!(on(&list, "Return", false).as_deref(), Some("spawn kitty"));
    assert_eq!(on(&list, "m", false), None, "unbound");
    assert_eq!(on(&list, "space", false).as_deref(), Some("palette"));
    // The core's keys are listed, and what the core keeps isn't the table's.
    assert_eq!(on(&list, "r", true).as_deref(), Some("reload"));
    assert!(list.iter().any(|b| b.action == "recovery" && b.key == "Delete"));
    // Changed while running.
    std::fs::write(c.dir.join("config/aizome/settings.toml"), "[keys.bindings]\n\"Super+Y\" = \"overview\"\n").unwrap();
    c.ok(Request::ReloadConfig);
    let list = bindings(&c);
    assert_eq!(on(&list, "y", false).as_deref(), Some("overview"));
    assert_eq!(on(&list, "m", false).as_deref(), Some("minimise"), "the default is back");
    assert_eq!(on(&list, "Return", false).as_deref(), Some("terminal"));
}

/// The real shell, on a private headless compositor. Needs a built shell:
/// `AIZOME_REFERENCE_TEST_SHELL=target/debug/aizome-shell cargo test -p
/// aizome-comp --test reference -- --ignored`.
#[test]
#[ignore = "needs a built aizome-shell"]
fn the_real_shell_shows_it_while_super_is_held() {
    use common::desktop::{program, shell_state, wait};
    let shell = std::env::var("AIZOME_REFERENCE_TEST_SHELL").expect("shell binary");
    let c = start();
    let _shell = program(&c, &shell, &[], "shell");
    wait("the shell's Deskbar", || {
        shell_state(&c, &shell)
            .is_some_and(|s| s["surfaces"].as_array().is_some_and(|ss| ss.iter().any(|s| s == "Deskbar")))
    });
    let a = app(&c);
    let open = |c: &Compositor| shell_state(c, &shell).map(|s| s["keyboard_reference"].clone());
    // A tap shows nothing.
    key(&c, "super", true);
    key(&c, "super", false);
    std::thread::sleep(PAST);
    assert_eq!(open(&c), Some(serde_json::Value::Null));
    // Held, it shows, and has the keyboard.
    key(&c, "super", true);
    wait("the reference", || open(&c).is_some_and(|v| v == ""));
    a.wait_seen("the reference took the keyboard", |s| !s.keyboard_focus);
    c.settle();
    keep(&c.screenshot(), "keyboard-reference-held");
    // Let go, it goes, and the app has the keyboard again.
    key(&c, "super", false);
    wait("the reference closed", || open(&c).is_some_and(|v| v.is_null()));
    a.wait_seen("the app has the keyboard", |s| s.keyboard_focus);
    // Typing with ❖ held searches, stays when ❖ is let go, and Escape ends it.
    key(&c, "super", true);
    wait("the reference again", || open(&c).is_some_and(|v| v == ""));
    a.wait_seen("the reference took the keyboard", |s| !s.keyboard_focus);
    c.settle();
    tap(&c, "s");
    wait("the search", || open(&c).is_some_and(|v| v == "s"));
    key(&c, "super", false);
    c.settle();
    assert_eq!(open(&c), Some(serde_json::json!("s")), "it stays for the search");
    keep(&c.screenshot(), "keyboard-reference-search");
    tap(&c, "c");
    wait("plain typing", || open(&c).is_some_and(|v| v == "sc"));
    tap(&c, "escape");
    wait("Escape closes it", || open(&c).is_some_and(|v| v.is_null()));
    a.wait_seen("the app has the keyboard", |s| s.keyboard_focus);
    assert!(!a.seen().keys.iter().any(|(k, _)| [KEY_S, 46].contains(k)), "a search key reached the app");
    // ❖Space still opens the palette, and no reference with it.
    chord(&c, "super+space");
    wait("the palette", || shell_state(&c, &shell).is_some_and(|s| s["palette"] == ""));
    assert_eq!(open(&c), Some(serde_json::Value::Null));
}

#[test]
fn a_double_press_shows_it_to_stay_and_closes_it_again() {
    let c = start();
    let _a = app(&c);
    let mut events = listen(&c);
    tap(&c, "super");
    tap(&c, "super");
    assert_eq!(next(&mut events).as_deref(), Some("keyboard-reference"));
    // One press isn't.
    tap(&c, "super");
    none_yet(&mut events);
    // Nor two with something between.
    tap(&c, "super");
    tap(&c, "a");
    tap(&c, "super");
    none_yet(&mut events);
}

#[test]
fn a_held_second_press_is_a_hold() {
    let c = start();
    let _a = app(&c);
    let mut events = listen(&c);
    tap(&c, "super");
    key(&c, "super", true);
    assert_eq!(next(&mut events).as_deref(), Some("keyboard-reference-show"));
    key(&c, "super", false);
    assert_eq!(next(&mut events).as_deref(), Some("keyboard-reference-hide"));
    none_yet(&mut events);
}

#[test]
fn each_gesture_has_the_modifier_chosen_for_it() {
    let settings = "[input.keyboard]\noptions = \"\"\n[keys]\nreference_hold_ms = 150\nreference_hold_key = \"ctrl\"\nreference_double_key = \"shift\"\n";
    let c = Compositor::start(Options { settings, ..Default::default() });
    let _a = app(&c);
    let mut events = listen(&c);
    // ❖ does neither now.
    key(&c, "super", true);
    none_yet(&mut events);
    key(&c, "super", false);
    tap(&c, "super");
    tap(&c, "super");
    none_yet(&mut events);
    // ⌃ held.
    key(&c, "ctrl", true);
    assert_eq!(next(&mut events).as_deref(), Some("keyboard-reference-show"));
    key(&c, "ctrl", false);
    assert_eq!(next(&mut events).as_deref(), Some("keyboard-reference-hide"));
    // ⇧ twice.
    tap(&c, "shift");
    tap(&c, "shift");
    assert_eq!(next(&mut events).as_deref(), Some("keyboard-reference"));
    // ⌃ with a key is an ordinary shortcut.
    key(&c, "ctrl", true);
    tap(&c, "c");
    none_yet(&mut events);
    key(&c, "ctrl", false);
}

#[test]
fn off_is_off() {
    let settings = "[input.keyboard]\noptions = \"\"\n[keys]\nreference_hold_key = \"off\"\nreference_double_key = \"off\"\nreference_hold_ms = 150\n";
    let c = Compositor::start(Options { settings, ..Default::default() });
    let _a = app(&c);
    let mut events = listen(&c);
    key(&c, "super", true);
    none_yet(&mut events);
    key(&c, "super", false);
    tap(&c, "super");
    tap(&c, "super");
    none_yet(&mut events);
}
