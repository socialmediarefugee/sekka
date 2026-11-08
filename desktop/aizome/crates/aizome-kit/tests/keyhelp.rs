//! What widgets tell the keyboard reference, against what they do: a key
//! listed works, and one that wouldn't work isn't listed.

use aizome_kit::prelude::*;
use aizome_kit::sidestep_ui::{Key, Modifiers, NamedKey};
use aizome_kit::testing::Harness;
use aizome_kit::widgets::scroll::list;
use aizome_kit::{KeyHint, column};

struct Probe {
    view: fn(&Probe) -> Element<Msg>,
    log: Vec<Msg>,
    text: String,
}

#[derive(Clone, Debug, PartialEq)]
enum Msg {
    Text(String),
    Submit,
    Picked(Vec<usize>),
    Opened(usize),
    Pressed,
}

impl Program for Probe {
    type Msg = Msg;
    fn info(&self) -> AppInfo {
        AppInfo::new("org.aizome.Probe", "Probe", "Test")
    }
    fn launched(&mut self, cx: &mut Cx<Msg>) {
        cx.open_window(WindowSpec::new("Probe").size(400.0, 300.0));
        cx.focus("target");
    }
    fn update(&mut self, msg: Msg, _cx: &mut Cx<Msg>) {
        if let Msg::Text(t) = &msg {
            self.text = t.clone();
        }
        self.log.push(msg);
    }
    fn view(&self, _w: WindowKey) -> Element<Msg> {
        (self.view)(self)
    }
}

fn harness(view: fn(&Probe) -> Element<Msg>) -> Harness<Probe> {
    let h = Harness::new(Probe { view, log: Vec::new(), text: "hello".into() });
    let mut h = h;
    let w = h.window();
    h.focus_window(w, true);
    h
}

fn titles(h: &Harness<Probe>) -> Vec<&'static str> {
    h.focused_key_help().expect("the keyboard").iter().map(|k: &KeyHint| k.title).collect()
}

#[test]
fn a_field_lists_return_only_with_a_submit_and_escape_only_when_it_clears() {
    let mut h = harness(|p| text_field(&p.text).on_change(Msg::Text).id("target").into());
    let t = titles(&h);
    assert!(t.contains(&"Back a Word") && t.contains(&"Delete Previous Word"), "{t:?}");
    assert!(!t.contains(&"Submit") && !t.contains(&"Clear"), "{t:?}");
    let w = h.window();
    h.named(w, NamedKey::Enter, Modifiers::NONE);
    assert!(h.program().log.is_empty(), "as listed, Return does nothing");

    let mut h = harness(|p| text_field(&p.text).on_change(Msg::Text).on_submit(Msg::Submit).id("target").into());
    assert!(titles(&h).contains(&"Submit"));
    let w = h.window();
    h.named(w, NamedKey::Enter, Modifiers::NONE);
    assert_eq!(h.program().log, [Msg::Submit]);

    let mut h = harness(|p| search_field(&p.text).on_change(Msg::Text).id("target").into());
    assert!(titles(&h).contains(&"Clear"));
    let w = h.window();
    h.named(w, NamedKey::Escape, Modifiers::NONE);
    assert_eq!(h.program().text, "");
    assert!(!titles(&h).contains(&"Clear"), "nothing left to clear");
}

#[test]
fn a_field_nothing_can_change_lists_no_deleting() {
    let h = harness(|p| text_field(&p.text).id("target").into());
    assert!(!titles(&h).contains(&"Delete Previous Word"));
}

#[test]
fn a_list_lists_open_only_when_it_opens() {
    fn rows() -> Vec<Element<Msg>> {
        vec![text("a").into(), text("b").into(), text("c").into()]
    }
    let mut h = harness(|_| list(rows()).on_select(Msg::Picked).id("target").into());
    let t = titles(&h);
    assert!(t.contains(&"Next Row") && !t.contains(&"Open"), "{t:?}");
    assert!(!t.contains(&"Extend Selection Down"), "one row at a time: {t:?}");
    let w = h.window();
    h.named(w, NamedKey::ArrowDown, Modifiers::NONE);
    assert!(h.program().log.iter().any(|m| matches!(m, Msg::Picked(_))), "Next Row works: {:?}", h.program().log);

    let mut h = harness(|_| list(rows()).on_select(Msg::Picked).on_activate(Msg::Opened).id("target").into());
    assert!(titles(&h).contains(&"Open"));
    let w = h.window();
    h.named(w, NamedKey::ArrowDown, Modifiers::NONE);
    h.named(w, NamedKey::Enter, Modifiers::NONE);
    assert!(h.program().log.iter().any(|m| matches!(m, Msg::Opened(_))), "{:?}", h.program().log);
}

#[test]
fn a_button_is_pressed_as_listed_and_a_dead_one_lists_nothing() {
    let mut h = harness(|_| {
        column![button("Go").on_press(Msg::Pressed).id("target"), button("Other").on_press(Msg::Submit)].into()
    });
    let w = h.window();
    h.named(w, NamedKey::Tab, Modifiers::NONE);
    let t = titles(&h);
    assert!(t.contains(&"Press"), "{t:?}");
    assert!(t.contains(&"Next Control"), "somewhere for Tab to go: {t:?}");
    h.key(w, Key::Character(" ".into()), Modifiers::NONE);
    assert_eq!(h.program().log.len(), 1, "{:?}", h.program().log);

    let mut h = harness(|_| button("Off").id("target").into());
    let w = h.window();
    h.named(w, NamedKey::Tab, Modifiers::NONE);
    assert!(!titles(&h).contains(&"Press"));
}

#[test]
fn tab_is_listed_only_with_somewhere_to_go() {
    let h = harness(|p| text_field(&p.text).on_change(Msg::Text).id("target").into());
    assert!(!titles(&h).contains(&"Next Control"));
}

#[test]
fn without_the_keyboard_there_is_nothing_new_to_say() {
    let mut h = harness(|p| text_field(&p.text).on_change(Msg::Text).id("target").into());
    assert!(h.focused_key_help().is_some());
    let w = h.window();
    h.focus_window(w, false);
    assert_eq!(h.focused_key_help(), None, "so what was last true stays published");
}
