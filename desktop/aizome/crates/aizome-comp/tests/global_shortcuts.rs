//! Global shortcuts the portal holds for apps, at the compositor: what's
//! accepted, who hears the key, and that a holder gone gives it back.

mod common;

use std::time::Duration;

use aizome_ipc::{Event, Events, GlobalShortcut, Request, Response, Synthetic};
use common::*;

const SETTINGS: &str = "[input.keyboard]\noptions = \"\"\n";
const KEY_M: u32 = 50;

fn start() -> Compositor {
    Compositor::start(Options { settings: SETTINGS, ..Default::default() })
}

fn chord(c: &Compositor, keys: &str) {
    c.ok(Request::Synthesize { events: vec![Synthetic::Chord { keys: keys.into() }] });
}

fn holder(c: &Compositor) -> Events {
    let e = aizome_ipc::Client::connect_to(&c.ipc).unwrap().events().unwrap();
    e.stream().set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    e
}

fn shortcut(id: &str, trigger: &str) -> GlobalShortcut {
    GlobalShortcut { id: id.into(), description: format!("{id}!"), trigger: trigger.into() }
}

fn set(e: &mut Events, session: &str, shortcuts: Vec<GlobalShortcut>) -> Vec<String> {
    let r = e.request(&Request::SetGlobalShortcuts {
        session: session.into(),
        app_id: "org.example.Chat".into(),
        shortcuts,
    });
    let Ok(Response::GlobalShortcuts { accepted }) = r else { panic!("{r:?}") };
    accepted.into_iter().map(|s| s.id).collect()
}

fn fired(e: &mut Events) -> Option<(String, String, bool)> {
    e.by_ref().find_map(|e| match e {
        Ok(Event::GlobalShortcut { session, id, pressed }) => Some(Some((session, id, pressed))),
        Ok(_) => None,
        Err(_) => Some(None),
    })?
}

fn bound(c: &Compositor) -> Vec<String> {
    let Response::KeyBindings { bindings } = c.request(Request::KeyBindings) else { panic!() };
    bindings.into_iter().filter(|b| b.owner == aizome_ipc::BindingOwner::App).map(|b| b.action).collect()
}

#[test]
fn the_system_and_typing_keep_their_keys() {
    let c = start();
    let mut e = holder(&c);
    let got = set(
        &mut e,
        "/s/1",
        vec![
            shortcut("free", "CTRL+ALT+m"),
            shortcut("palette", "LOGO+space"),
            shortcut("reload", "CTRL+LOGO+r"),
            shortcut("letter", "a"),
            shortcut("shifted", "SHIFT+a"),
            shortcut("again", "CTRL+ALT+m"),
            shortcut("nonsense", "HYPER+q"),
            shortcut("function", "F9"),
        ],
    );
    assert_eq!(got, ["free", "function"]);
    let mut other = holder(&c);
    assert!(set(&mut other, "/s/2", vec![shortcut("mine", "CTRL+ALT+m")]).is_empty(), "first come");
}

#[test]
fn only_the_holder_hears_it_and_the_app_doesnt() {
    let c = start();
    let a = c.client(Spec::new("org.aizome.Test", 0x2222cc));
    c.wait_window("org.aizome.Test");
    a.wait_seen("keyboard focus", |s| s.keyboard_focus);
    let mut e = holder(&c);
    let mut bystander = holder(&c);
    set(&mut e, "/s/1", vec![shortcut("mute", "CTRL+ALT+m")]);
    chord(&c, "ctrl+alt+m");
    assert_eq!(fired(&mut e), Some(("/s/1".into(), "mute".into(), true)));
    assert_eq!(fired(&mut e), Some(("/s/1".into(), "mute".into(), false)));
    c.settle();
    assert!(!a.seen().keys.iter().any(|(k, _)| *k == KEY_M), "the app heard it");
    bystander.stream().set_read_timeout(Some(Duration::from_millis(300))).unwrap();
    assert_eq!(fired(&mut bystander), None, "nor anyone else");
}

#[test]
fn it_is_listed_while_held_and_given_back() {
    let c = start();
    let a = c.client(Spec::new("org.aizome.Test", 0x2222cc));
    c.wait_window("org.aizome.Test");
    a.wait_seen("keyboard focus", |s| s.keyboard_focus);
    let mut e = holder(&c);
    set(&mut e, "/s/1", vec![shortcut("mute", "CTRL+ALT+m")]);
    assert_eq!(bound(&c), ["global:org.example.Chat:mute"]);
    // Emptied, the session's keys go.
    assert!(set(&mut e, "/s/1", vec![]).is_empty());
    assert!(bound(&c).is_empty());
    set(&mut e, "/s/1", vec![shortcut("mute", "CTRL+ALT+m")]);
    // The holder gone (the portal crashed), the app has the key again.
    drop(e);
    c.settle();
    assert!(bound(&c).is_empty());
    chord(&c, "ctrl+alt+m");
    a.wait_seen("the key in the app", |s| s.keys.iter().any(|(k, _)| *k == KEY_M));
}

#[test]
fn it_needs_a_connection_to_hear_it() {
    let c = start();
    let r = c.request(Request::SetGlobalShortcuts {
        session: "/s/1".into(),
        app_id: String::new(),
        shortcuts: vec![shortcut("m", "F9")],
    });
    assert!(matches!(r, Response::Error { .. }), "{r:?}");
}

#[test]
fn a_lost_keyboard_lets_go() {
    let c = start();
    let mut e = holder(&c);
    set(&mut e, "/s/1", vec![shortcut("f", "F9")]);
    c.ok(Request::Synthesize {
        events: vec![Synthetic::PlugKeyboard {
            name: "One".into(),
            id: "046d:c31c".into(),
            bus: aizome_ipc::KeyboardBus::Usb,
        }],
    });
    c.ok(Request::Synthesize {
        events: vec![Synthetic::KeyOn { keyboard: "One".into(), key: "f9".into(), pressed: true }],
    });
    assert_eq!(fired(&mut e), Some(("/s/1".into(), "f".into(), true)));
    c.ok(Request::Synthesize { events: vec![Synthetic::UnplugKeyboard { name: "One".into() }] });
    assert_eq!(fired(&mut e), Some(("/s/1".into(), "f".into(), false)));
}
