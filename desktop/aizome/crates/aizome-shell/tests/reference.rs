//! The keyboard reference, headless: what it lists, how it narrows, and
//! that it only ever shows.

mod common;

use aizome_ipc::{BindingContext, BindingOwner, Event, KeyBinding, Response};
use aizome_kit::sidestep_ui::{Key, Modifiers, NamedKey};
use aizome_shell::ipc::IpcEvent;
use aizome_shell::reference::ReferenceEvent;
use aizome_shell::reference::catalog::{Availability, Source};
use aizome_shell::reference::view::ReferenceMsg;
use aizome_shell::shell::{KEY_BINDINGS_TAG, Msg, Shell};
use aizome_shell_proto as proto;
use common::*;

type H = aizome_kit::testing::Harness<Shell>;

fn binding(ctrl: bool, shift: bool, logo: bool, key: &str, action: &str) -> KeyBinding {
    let owner = if action == "palette" { BindingOwner::Shell } else { BindingOwner::Compositor };
    KeyBinding {
        ctrl,
        alt: false,
        shift,
        logo,
        key: key.into(),
        action: action.into(),
        owner,
        context: None,
        custom: false,
        label: None,
        app_id: None,
    }
}

fn bindings() -> Vec<KeyBinding> {
    let mut quit = binding(false, false, true, "q", "terminal-quit");
    quit.context = Some(BindingContext::Terminal);
    vec![
        binding(false, false, true, "space", "palette"),
        binding(false, false, true, "h", "hide-app"),
        binding(true, false, true, "Up", "overview"),
        binding(true, true, true, "Left", "take-to-previous-desk"),
        binding(false, true, true, "4", "screenshot-area"),
        quit,
    ]
}

fn say_bindings(h: &mut H, list: Vec<KeyBinding>) {
    h.send(Msg::Ipc(IpcEvent::Reply { tag: KEY_BINDINGS_TAG, response: Response::KeyBindings { bindings: list } }));
}

fn event(h: &mut H, action: &str) {
    h.send(Msg::Ipc(IpcEvent::Event(Event::Binding { action: action.into(), pointer: None, output: None })));
}

fn open(h: &mut H) -> aizome_kit::WindowKey {
    say_bindings(h, bindings());
    event(h, "keyboard-reference-show");
    window_titled(h, "Keyboard Reference")
}

fn modifiers(h: &mut H, ctrl: bool, alt: bool, shift: bool, logo: bool) {
    h.send(Msg::Ipc(IpcEvent::Event(Event::ReferenceModifiers { ctrl, alt, shift, logo })));
}

fn titles(h: &H) -> (Vec<String>, Vec<String>) {
    let s = h.program();
    let r = s.reference.as_ref().expect("showing");
    let v = s.reference_view_of(r);
    let of = |g: &[aizome_shell::reference::catalog::Group]| -> Vec<String> {
        g.iter().flat_map(|g| g.rows.iter().map(|e| e.title.clone())).collect()
    };
    (of(&v.app), of(&v.desktop))
}

#[test]
fn it_lists_the_focused_apps_menus_and_the_compositors_bindings() {
    let mut h = scene(false);
    let p = open(&mut h);
    let s = h.program().reference.as_ref().unwrap();
    assert!(s.catalog.app_published && s.catalog.desktop_known);
    assert_eq!(s.catalog.app_name.as_deref(), Some("Editor"));
    assert!(s.catalog.app.iter().all(|e| e.source == Source::AppMenu));
    let bold = s.catalog.app.iter().find(|e| e.title == "Bold").expect("Bold, from the Format menu");
    assert_eq!(bold.category, "Format");
    assert_eq!(bold.trigger.label(), "❖B");
    assert_eq!(s.catalog.desktop.len(), bindings().len());
    let texts = h.texts(p);
    assert!(texts.iter().any(|t| t == "Editor"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "Aizome"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "Desks Overview ⌃❖↑"), "{texts:?}");
}

#[test]
fn letting_go_closes_it_and_a_tap_of_the_binding_keeps_it() {
    let mut h = scene(false);
    open(&mut h);
    event(&mut h, "keyboard-reference-hide");
    assert!(h.program().reference.is_none());
    assert!(!h.windows().iter().any(|k| h.title(*k) == "Keyboard Reference"));
    // Opened by its action, it stays until Escape.
    event(&mut h, "keyboard-reference");
    let p = window_titled(&h, "Keyboard Reference");
    event(&mut h, "keyboard-reference-hide");
    assert!(h.program().reference.is_some());
    h.named(p, NamedKey::Escape, Modifiers::NONE);
    assert!(h.program().reference.is_none());
}

#[test]
fn typing_with_super_held_searches_and_keeps_it_open() {
    let mut h = scene(false);
    let p = open(&mut h);
    h.key(p, Key::Character("c".into()), Modifiers::SUPER);
    h.key(p, Key::Character("a".into()), Modifiers::SUPER);
    h.key(p, Key::Character("p".into()), Modifiers::SUPER);
    let r = h.program().reference.as_ref().unwrap();
    assert_eq!(r.query, "cap");
    assert!(r.pinned);
    let (_, desktop) = titles(&h);
    assert!(desktop.contains(&"Screenshot of an Area".to_owned()), "{desktop:?}");
    event(&mut h, "keyboard-reference-hide");
    assert!(h.program().reference.is_some(), "❖ let go: it stays for the search");
    // ❖ let go, the field has the keys: plain typing, and ❖A is its own.
    h.type_text(p, "ture");
    assert_eq!(h.program().reference.as_ref().unwrap().query, "capture");
    h.send(Msg::Reference(ReferenceEvent::Ui(ReferenceMsg::Query("mission".into()))));
    assert_eq!(titles(&h).1, ["Desks Overview"]);
}

#[test]
fn modifiers_narrow_it_to_what_they_start() {
    let mut h = scene(false);
    open(&mut h);
    let (_, all) = titles(&h);
    modifiers(&mut h, false, false, false, true);
    assert_eq!(titles(&h).1, all, "❖ alone is what holds it open");
    modifiers(&mut h, false, false, true, true);
    assert_eq!(titles(&h).1, ["Take Window to Previous Desk", "Screenshot of an Area"]);
    modifiers(&mut h, true, false, false, true);
    assert_eq!(titles(&h).1, ["Desks Overview", "Take Window to Previous Desk"]);
    modifiers(&mut h, false, false, false, true);
    assert_eq!(titles(&h).1, all);
}

#[test]
fn it_follows_the_focus_menus_and_bindings_while_it_shows() {
    let mut h = scene(false);
    open(&mut h);
    let before = h.program().reference.as_ref().unwrap().catalog.app.len();
    // The app's menus change, and a command goes grey.
    let mut menus = editor_menus();
    let format = menus.iter_mut().find(|m| m.title == "Format").unwrap();
    let bold = format.items.iter_mut().find(|i| i.label == "Bold").unwrap();
    bold.enabled = false;
    format.items.push(proto::Item {
        id: 9001,
        label: "Newly Added".into(),
        enabled: true,
        shortcut: Some(proto::Shortcut { key: "J".into(), command: true, ..Default::default() }),
        ..Default::default()
    });
    h.send(Msg::Server(aizome_shell::apps::server::ServerEvent::Message(1, proto::AppMessage::Menus { menus })));
    let c = &h.program().reference.as_ref().unwrap().catalog;
    assert_eq!(c.app.len(), before + 1);
    assert_eq!(c.app.iter().find(|e| e.title == "Bold").unwrap().availability, Availability::Disabled);
    // The bindings change.
    say_bindings(&mut h, vec![binding(false, false, true, "y", "overview")]);
    assert_eq!(titles(&h).1, ["Desks Overview"]);
}

#[test]
fn an_app_gone_leaves_no_stale_list() {
    let mut h = scene(false);
    open(&mut h);
    assert!(h.program().reference.as_ref().unwrap().catalog.app_published);
    h.send(Msg::Server(aizome_shell::apps::server::ServerEvent::Gone(1)));
    let c = &h.program().reference.as_ref().unwrap().catalog;
    assert!(!c.app_published, "its menus went with it");
    assert!(c.app.iter().all(|e| e.source != Source::AppMenu));
    let p = window_titled(&h, "Keyboard Reference");
    assert!(h.texts(p).iter().any(|t| t.contains("doesn't tell Aizome")), "{:?}", h.texts(p));
}

#[test]
fn without_the_compositors_word_it_says_so() {
    let mut h = scene(false);
    event(&mut h, "keyboard-reference-show");
    let p = window_titled(&h, "Keyboard Reference");
    assert!(!h.program().reference.as_ref().unwrap().catalog.desktop_known);
    assert!(h.texts(p).iter().any(|t| t.contains("aren't available")), "{:?}", h.texts(p));
}

#[test]
fn a_row_does_nothing() {
    let mut h = scene(false);
    let p = open(&mut h);
    assert!(h.click_text(p, "Bold ❖B"), "the row is there to click");
    let r = h.program().reference.as_ref().expect("still showing");
    assert!(r.query.is_empty() && !r.pinned, "and nothing changed");
}

#[test]
fn the_lock_takes_it_away() {
    let mut h = scene(false);
    open(&mut h);
    h.send(Msg::Ipc(IpcEvent::Event(Event::Binding { action: "lock".into(), pointer: None, output: None })));
    assert!(h.program().reference.is_none());
}

#[test]
fn large_and_empty_lists_lay_out() {
    let mut h = scene(false);
    let many: Vec<KeyBinding> =
        (1..=400).map(|i| binding(false, false, true, "a", &format!("go-to-desk-{i}"))).collect();
    say_bindings(&mut h, many);
    event(&mut h, "keyboard-reference-show");
    let p = window_titled(&h, "Keyboard Reference");
    h.save_png(p, shots().join("reference-large.png"), 1.0);
    event(&mut h, "keyboard-reference-hide");
    say_bindings(&mut h, Vec::new());
    event(&mut h, "keyboard-reference-show");
    let p = window_titled(&h, "Keyboard Reference");
    assert!(h.texts(p).iter().any(|t| t == "Aizome"));
}

#[test]
fn its_size_follows_the_display() {
    use aizome_kit::layout::Size;
    use aizome_shell::reference::view::{SHADOW, size};
    let big = size(Size::new(2560.0, 1440.0));
    assert_eq!((big.width - SHADOW, big.height - SHADOW), (1120.0, 780.0));
    let small = size(Size::new(800.0, 600.0));
    assert_eq!((small.width - SHADOW, small.height - SHADOW), (752.0, 536.0));
    let phone = size(Size::new(360.0, 300.0));
    assert!(phone.width - SHADOW <= 320.0 && phone.height - SHADOW <= 240.0);
}

#[test]
fn it_is_drawn_in_aizomes_look() {
    for (day, name) in [(false, "reference-night.png"), (true, "reference-day.png")] {
        let mut h = scene(day);
        say_bindings(&mut h, Vec::new());
        let p = open(&mut h);
        h.save_png(p, shots().join(name), 2.0);
    }
}

fn key_help(h: &mut H, commands: Vec<proto::KeyHelp>, focused: Vec<proto::KeyHelp>) {
    h.send(Msg::Server(aizome_shell::apps::server::ServerEvent::Message(
        1,
        proto::AppMessage::KeyHelp { commands, focused },
    )));
}

fn help(id: &str, category: &str, title: &str, key: &str) -> proto::KeyHelp {
    proto::KeyHelp {
        id: id.into(),
        title: title.into(),
        category: category.into(),
        shortcut: proto::Shortcut { key: key.into(), ..Default::default() },
        enabled: true,
    }
}

#[test]
fn keys_an_app_describes_come_after_its_menus_and_widgets_are_marked() {
    let mut h = scene(false);
    open(&mut h);
    key_help(
        &mut h,
        vec![help("next", "Viewing", "Next Photo", "Right")],
        vec![help("Text Field/word-left", "Text Field", "Back a Word", "Left")],
    );
    let c = &h.program().reference.as_ref().unwrap().catalog;
    let next = c.app.iter().find(|e| e.title == "Next Photo").expect("a registered command");
    assert_eq!((next.source, next.availability), (Source::AppRegistered, Availability::Available));
    let word = c.app.iter().find(|e| e.title == "Back a Word").expect("the focused widget's");
    assert_eq!((word.source, word.availability), (Source::Widget, Availability::Focused));
    // The menus' come first, then the app's, then the widget's.
    let at = |t: &str| c.app.iter().position(|e| e.title == t).unwrap();
    assert!(at("Bold") < at("Next Photo") && at("Next Photo") < at("Back a Word"));
    // It follows the focus, and goes with the app.
    key_help(&mut h, vec![], vec![]);
    assert!(h.program().reference.as_ref().unwrap().catalog.app.iter().all(|e| e.title != "Back a Word"));
    key_help(&mut h, vec![], vec![help("x", "List", "Next Row", "Down")]);
    h.send(Msg::Server(aizome_shell::apps::server::ServerEvent::Gone(1)));
    assert!(h.program().reference.as_ref().unwrap().catalog.app.iter().all(|e| e.title != "Next Row"));
}

#[test]
fn a_global_shortcut_is_listed_as_the_apps_and_narrows_with_the_rest() {
    let mut h = scene(false);
    let mut list = bindings();
    list.push(KeyBinding {
        ctrl: true,
        alt: true,
        shift: false,
        logo: false,
        key: "m".into(),
        action: "global:org.example.Chat:mute".into(),
        owner: BindingOwner::App,
        context: None,
        custom: false,
        label: Some("Mute".into()),
        app_id: Some("org.example.Chat".into()),
    });
    say_bindings(&mut h, list);
    event(&mut h, "keyboard-reference-show");
    assert!(titles(&h).1.contains(&"Mute (org.example.Chat)".to_owned()));
    let p = window_titled(&h, "Keyboard Reference");
    assert!(h.texts(p).iter().any(|t| t == "Global Shortcuts from Apps"), "{:?}", h.texts(p));
}

#[test]
fn the_toolchest_offers_it_to_stay() {
    let mut h = scene(false);
    h.send(Msg::Run(aizome_shell::actions::Action::KeyboardReference));
    assert!(h.program().reference.as_ref().expect("open").pinned);
}

#[test]
fn a_narrow_display_stacks_the_columns() {
    let mut h = scene(false);
    h.set_outputs(vec![aizome_kit::Output { frame: aizome_kit::Rect::new(0.0, 0.0, 700.0, 500.0), ..output() }]);
    h.send(Msg::Nothing);
    let p = open(&mut h);
    let row = h.find(p, "Undo Bold ❖Z").expect("a row of the app's");
    assert!(row.width() > 500.0, "the whole width, the other list below it: {row:?}");
    h.save_png(p, shots().join("reference-narrow.png"), 2.0);
}

#[test]
fn a_hold_on_another_modifier_keeps_it_open_without_narrowing() {
    let mut h = scene(false);
    h.program_mut().settings.keys.reference_hold_key = "ctrl".into();
    let p = open(&mut h);
    let (_, all) = titles(&h);
    modifiers(&mut h, true, false, false, false);
    assert_eq!(titles(&h).1, all, "⌃ is what's holding it open");
    modifiers(&mut h, true, false, true, false);
    assert_eq!(titles(&h).1, ["Take Window to Previous Desk"], "⌃⇧ narrows to what it starts");
    modifiers(&mut h, true, false, false, false);
    // Typing with ⌃ held starts a search, as with ❖.
    h.key(p, Key::Character("c".into()), Modifiers::CONTROL);
    let r = h.program().reference.as_ref().unwrap();
    assert_eq!(r.query, "c");
    assert!(r.pinned);
}

#[test]
fn opened_by_a_double_press_it_has_the_field_ready_and_stays() {
    let mut h = scene(false);
    say_bindings(&mut h, bindings());
    event(&mut h, "keyboard-reference");
    let p = window_titled(&h, "Keyboard Reference");
    event(&mut h, "keyboard-reference-hide");
    assert!(h.program().reference.is_some(), "nothing is holding it");
    h.type_text(p, "desk");
    assert_eq!(h.program().reference.as_ref().unwrap().query, "desk");
    event(&mut h, "keyboard-reference");
    assert!(h.program().reference.is_none(), "again closes it");
}
