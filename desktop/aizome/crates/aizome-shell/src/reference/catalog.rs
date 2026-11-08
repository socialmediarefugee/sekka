//! What the keyboard reference lists: descriptions of the shortcuts each
//! owner already has. The compositor's table says what its keys do, and an
//! app's menus say what its keys do; nothing here binds or runs a key.
//!
//! Untrusted text comes in with an app's menus, so it's cut to size here.

use aizome_config::ReferenceKey;
use aizome_ipc::{BindingContext, BindingOwner, KeyBinding};
use aizome_search::{Candidate, Query, rank};
use aizome_shell_proto as proto;

use crate::menus::build::kit_shortcut;
use crate::menus::model::Menu;

/// As many of an app's shortcuts as the reference will list.
pub const MAX_APP_ENTRIES: usize = 500;
/// As long as a title or a category gets, in characters.
const MAX_TEXT: usize = 120;

/// Where an entry came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    /// The compositor's core, which keeps a few keys for itself.
    Core,
    /// The compositor's binding table.
    Compositor,
    /// The compositor's table, for an action the shell carries out.
    Shell,
    /// The menus the focused app published.
    AppMenu,
    /// Keys the focused app says it answers outside its menus.
    AppRegistered,
    /// What the focused widget answers.
    Widget,
    /// A global shortcut an app holds, as the compositor accepted it.
    GlobalPortal,
    /// The menus the shell makes for an app that publishes none.
    FallbackMenu,
    /// The desktop's own menus, with no window focused.
    DesktopMenu,
}

/// Whether a shortcut will do what it says now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Availability {
    Available,
    /// The app has it greyed out at the moment.
    Disabled,
    /// It applies only in some places.
    Contextual(&'static str),
    /// It applies to the control that has the focus, and only there.
    Focused,
    /// A binding of Aizome's answers these keys first.
    Shadowed,
}

/// One shortcut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Survives reordering and relabelling: the action or the menu item's id.
    pub id: String,
    pub title: String,
    pub category: String,
    pub trigger: proto::Shortcut,
    pub source: Source,
    pub availability: Availability,
    /// Matched by search, not shown.
    pub keywords: Vec<String>,
}

/// What the reference knows at the moment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Catalog {
    pub app_name: Option<String>,
    /// The focused app publishes its own menus: its list is its own word.
    pub app_published: bool,
    pub app: Vec<Entry>,
    pub desktop: Vec<Entry>,
    /// The compositor has said what its bindings are.
    pub desktop_known: bool,
}

/// The modifiers held.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Held {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub logo: bool,
}

impl Held {
    /// The modifier holding the reference open, as what's held.
    pub fn only(key: ReferenceKey) -> Held {
        Held {
            ctrl: key == ReferenceKey::Ctrl,
            alt: key == ReferenceKey::Alt,
            shift: key == ReferenceKey::Shift,
            logo: key == ReferenceKey::Super,
        }
    }

    /// Whether anything is held beyond what holds the reference open.
    fn narrows(&self, holding: ReferenceKey) -> bool {
        *self != Held::default() && *self != Held::only(holding)
    }

    /// Whether a shortcut uses everything that's held.
    fn starts(&self, t: &proto::Shortcut) -> bool {
        (!self.ctrl || t.ctrl) && (!self.alt || t.alt) && (!self.shift || t.shift) && (!self.logo || t.command)
    }
}

/// Shortcuts under a heading.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub category: String,
    pub rows: Vec<Entry>,
}

/// The heading apps' global shortcuts go under.
const GLOBAL: &str = "Global Shortcuts from Apps";

/// Aizome's headings, in the order they're listed. An app's headings are its
/// menus' own, in their order.
const CATEGORIES: [&str; 9] =
    ["Find & Launch", "Windows", "Tabs", "Desks", "Capture", "Session", "Hardware Keys", GLOBAL, "Other"];

/// What an action is called and where it's listed: words for the reference,
/// not a list of bindings (an action nobody bound is never looked up here).
fn describe(action: &str) -> (String, &'static str, &'static [&'static str]) {
    if let Some(n) = action.strip_prefix("go-to-desk-") {
        return (format!("Go to Desk {n}"), "Desks", &["workspace", "switch"]);
    }
    if let Some(n) = action.strip_prefix("take-to-desk-") {
        return (format!("Take Window to Desk {n}"), "Desks", &["workspace", "move"]);
    }
    if let Some(n) = action.strip_prefix("vt-") {
        return (format!("Switch to Console {n}"), "Session", &["virtual terminal", "tty"]);
    }
    if let Some(cmd) = action.strip_prefix("spawn ") {
        return (format!("Run {cmd}"), "Find & Launch", &["launch", "command", "custom"]);
    }
    let (title, category, words): (&str, &'static str, &'static [&'static str]) = match action {
        "palette" => ("Command Palette", "Find & Launch", &["search", "commands", "strip"]),
        "toolchest" => ("Toolchest", "Find & Launch", &["applications", "launcher", "start"]),
        "terminal" => ("New Terminal", "Find & Launch", &["shell", "console", "hotaru"]),
        "menu-bar" => ("Focus the Menu Bar", "Find & Launch", &["menus", "keyboard"]),
        "keyboard-reference" => ("Keyboard Reference", "Find & Launch", &["shortcuts", "keys", "help"]),
        "switcher" => ("Switch Apps", "Windows", &["alt tab", "task switcher"]),
        "switcher-reverse" => ("Switch Apps, Backwards", "Windows", &["alt tab", "task switcher"]),
        "next-window-of-app" => ("Next Window of App", "Windows", &["cycle"]),
        "hide-app" => ("Hide App", "Windows", &[]),
        "hide-others" => ("Hide Others", "Windows", &[]),
        "minimise" => ("Minimise", "Windows", &["minimize", "park"]),
        "fill" => ("Fill", "Windows", &["maximise", "maximize", "zoom", "tile"]),
        "split-left" => ("Split Left", "Windows", &["tile", "half", "arrange"]),
        "split-right" => ("Split Right", "Windows", &["tile", "half", "arrange"]),
        "fullscreen" => ("Full Screen", "Windows", &[]),
        "window-menu" => ("Window Menu", "Windows", &["marking menu"]),
        "terminal-close" => ("Close Window", "Windows", &["terminal"]),
        "terminal-quit" => ("Quit", "Windows", &["terminal"]),
        "stack-with-behind" => ("Stack with Window Behind", "Tabs", &["group", "tab"]),
        "unstack" => ("Take Out of Stack", "Tabs", &["group", "tab", "detach"]),
        "previous-tab" => ("Previous Tab", "Tabs", &["group"]),
        "next-tab" => ("Next Tab", "Tabs", &["group"]),
        "move-tab-left" => ("Move Tab Left", "Tabs", &["group", "reorder"]),
        "move-tab-right" => ("Move Tab Right", "Tabs", &["group", "reorder"]),
        "previous-desk" => ("Previous Desk", "Desks", &["workspace"]),
        "next-desk" => ("Next Desk", "Desks", &["workspace"]),
        "take-to-previous-desk" => ("Take Window to Previous Desk", "Desks", &["workspace", "move"]),
        "take-to-next-desk" => ("Take Window to Next Desk", "Desks", &["workspace", "move"]),
        "overview" => ("Desks Overview", "Desks", &["mission control", "expose", "workspace"]),
        "screenshot-screen" => ("Screenshot of the Screen", "Capture", &["capture", "picture"]),
        "screenshot-area" => ("Screenshot of an Area", "Capture", &["capture", "picture", "region"]),
        "screenshot-window" => ("Screenshot of the Window", "Capture", &["capture", "picture"]),
        "screenshot-tool" => ("Capture Menu", "Capture", &["screenshot", "record", "video"]),
        "record" => ("Start or Stop Recording", "Capture", &["screencast", "video", "screenshot"]),
        "record-screen" => ("Record the Screen", "Capture", &["screencast", "video"]),
        "record-area" => ("Record an Area", "Capture", &["screencast", "video"]),
        "stop-recording" => ("Stop Recording", "Capture", &["screencast", "video"]),
        "lock" => ("Lock Screen", "Session", &["away", "security"]),
        "reload" => ("Reload Aizome", "Session", &["restart", "compositor"]),
        "recovery" => ("Recovery", "Session", &["force quit", "task manager", "frozen", "ctrl alt delete"]),
        "quit" => ("End the Session", "Session", &["log out", "sign out"]),
        "power-key" => ("Power Key", "Hardware Keys", &["shut down", "sleep"]),
        "volume-up" => ("Volume Up", "Hardware Keys", &["sound", "audio", "louder"]),
        "volume-down" => ("Volume Down", "Hardware Keys", &["sound", "audio", "quieter"]),
        "mute" => ("Mute", "Hardware Keys", &["sound", "audio"]),
        "mic-mute" => ("Mute Microphone", "Hardware Keys", &["sound", "audio", "mic"]),
        "brightness-up" => ("Brighter", "Hardware Keys", &["display", "brightness"]),
        "brightness-down" => ("Dimmer", "Hardware Keys", &["display", "brightness"]),
        "play-pause" => ("Play or Pause", "Hardware Keys", &["media", "music"]),
        "next" => ("Next Track", "Hardware Keys", &["media", "music"]),
        "previous" => ("Previous Track", "Hardware Keys", &["media", "music"]),
        "stop" => ("Stop Playing", "Hardware Keys", &["media", "music"]),
        other => return (other.replace('-', " "), "Other", &[]),
    };
    (title.to_owned(), category, words)
}

/// A keysym's name as a shortcut's key.
fn key_of_keysym(name: &str) -> String {
    match name {
        "Return" | "KP_Enter" => "Enter".into(),
        "space" => "Space".into(),
        "BackSpace" => "Backspace".into(),
        "Prior" => "PageUp".into(),
        "Next" => "PageDown".into(),
        "grave" => "`".into(),
        "minus" => "-".into(),
        "equal" => "=".into(),
        "bracketleft" => "[".into(),
        "bracketright" => "]".into(),
        "backslash" => "\\".into(),
        "semicolon" => ";".into(),
        "apostrophe" => "'".into(),
        "comma" => ",".into(),
        "period" => ".".into(),
        "slash" => "/".into(),
        k if k.chars().count() == 1 => k.to_uppercase(),
        k => k.into(),
    }
}

/// What a key is called on its cap: Aizome's glyphs (the kit's formatter)
/// and, for a key that only hardware has, its name in words.
pub fn key_cap(key: &str) -> String {
    if let Some(n) = key.strip_prefix("XF86Switch_VT_") {
        return format!("Console {n}");
    }
    let hardware = match key {
        "XF86AudioRaiseVolume" => "Volume +",
        "XF86AudioLowerVolume" => "Volume −",
        "XF86AudioMute" => "Mute",
        "XF86AudioMicMute" => "Mic Mute",
        "XF86MonBrightnessUp" => "Brightness +",
        "XF86MonBrightnessDown" => "Brightness −",
        "XF86AudioPlay" => "Play",
        "XF86AudioPause" => "Pause",
        "XF86AudioNext" => "Next",
        "XF86AudioPrev" => "Previous",
        "XF86AudioStop" => "Stop",
        "XF86PowerOff" => "Power",
        "Print" => "Print",
        k if k.starts_with("XF86") => k.trim_start_matches("XF86"),
        _ => "",
    };
    if !hardware.is_empty() {
        return hardware.to_owned();
    }
    let s = proto::Shortcut { key: key.to_owned(), ..Default::default() };
    kit_shortcut(&s).map(|k| k.key_label()).unwrap_or_else(|| key.to_owned())
}

/// A shortcut as keycaps, modifiers in Aizome's order.
pub fn keycaps(t: &proto::Shortcut) -> Vec<String> {
    let shown = proto::Shortcut { key: key_cap(&t.key), ..t.clone() };
    crate::palette::keycaps(&shown)
}

/// Keys spelled the same way, however an owner writes them.
fn canonical(key: &str) -> String {
    match key {
        "↑" => "Up".into(),
        "↓" => "Down".into(),
        "←" => "Left".into(),
        "→" => "Right".into(),
        "↩" | "Return" => "Enter".into(),
        k if k.chars().count() == 1 => k.to_uppercase(),
        k => k.to_owned(),
    }
}

/// Whether two shortcuts are the same keys, however each owner spells them.
fn same_keys(a: &proto::Shortcut, b: &proto::Shortcut) -> bool {
    (a.ctrl, a.alt, a.shift, a.command) == (b.ctrl, b.alt, b.shift, b.command) && canonical(&a.key) == canonical(&b.key)
}

/// Text an app sent, as it may be shown: no control characters, and bounded.
fn cut(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(MAX_TEXT).collect()
}

/// Words a search for these keys might use.
fn key_words(t: &proto::Shortcut) -> Vec<String> {
    let mut v = vec![t.label(), keycaps(t).concat(), t.key.to_lowercase()];
    for (on, words) in
        [(t.command, "super command cmd win logo"), (t.shift, "shift"), (t.alt, "alt option"), (t.ctrl, "ctrl control")]
    {
        if on {
            v.push(words.to_owned());
        }
    }
    v
}

/// An app's global shortcut, in the words the app gave and with its name:
/// what it's called is the app's say, whose it is isn't.
fn global_title(b: &KeyBinding) -> String {
    let what = b.label.as_deref().map(cut).unwrap_or_else(|| "Shortcut".to_owned());
    match b.app_id.as_deref() {
        Some(app) => format!("{what} ({})", cut(app)),
        None => what,
    }
}

/// The compositor's bindings as entries, in the order they're listed.
pub fn desktop_entries(bindings: &[KeyBinding]) -> Vec<Entry> {
    let mut out: Vec<Entry> = bindings
        .iter()
        .map(|b| {
            let (title, category, words) = match b.owner {
                BindingOwner::App => (global_title(b), GLOBAL, &[][..]),
                _ => describe(&b.action),
            };
            let trigger = proto::Shortcut {
                key: key_of_keysym(&b.key),
                command: b.logo,
                shift: b.shift,
                alt: b.alt,
                ctrl: b.ctrl,
            };
            let source = match b.owner {
                BindingOwner::Core => Source::Core,
                BindingOwner::Compositor => Source::Compositor,
                BindingOwner::Shell => Source::Shell,
                BindingOwner::App => Source::GlobalPortal,
            };
            let availability = match b.context {
                Some(BindingContext::Terminal) => Availability::Contextual("In terminals"),
                Some(BindingContext::AizomeApps) => Availability::Contextual("Over Aizome's apps"),
                None => Availability::Available,
            };
            let mut keywords = key_words(&trigger);
            keywords.extend(words.iter().map(|w| (*w).to_owned()));
            keywords.push(category.to_owned());
            keywords.push(b.action.clone());
            keywords.extend(b.app_id.iter().map(|a| cut(a)));
            Entry {
                id: format!("desktop:{}:{}", b.action, trigger.label()),
                title,
                category: category.to_owned(),
                trigger,
                source,
                availability,
                keywords,
            }
        })
        .collect();
    let place = |e: &Entry| CATEGORIES.iter().position(|c| *c == e.category).unwrap_or(CATEGORIES.len());
    out.sort_by_key(place);
    out
}

/// The shortcuts in `menus`, in menu order. A disabled item is still
/// listed: it's the app's shortcut, unavailable for now.
pub fn app_entries(app_id: &str, menus: &[Menu], source: Source) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for m in menus {
        for f in m.flatten() {
            let Some(trigger) = f.entry.shortcut.clone() else { continue };
            if out.len() == MAX_APP_ENTRIES {
                return out;
            }
            let id = format!("app:{app_id}:{}", f.entry.id);
            if out.iter().any(|e| e.id == id) {
                continue;
            }
            let category = cut(&m.title);
            let mut keywords = key_words(&trigger);
            keywords.push(category.clone());
            keywords.push(cut(&f.trail_label()));
            out.push(Entry {
                id,
                title: cut(&f.entry.label),
                category,
                trigger,
                source,
                availability: if f.entry.enabled { Availability::Available } else { Availability::Disabled },
                keywords,
            });
        }
    }
    out
}

/// Keys an app described beyond its menus, after what the menus list: a
/// key the menus already have is the menus' to describe.
pub fn described_entries(app_id: &str, list: &[proto::KeyHelp], source: Source, menus: &[Entry]) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for k in list.iter().take(MAX_APP_ENTRIES) {
        let prefix = if source == Source::Widget { "widget" } else { "registered" };
        let id = format!("app:{app_id}:{prefix}:{}", cut(&k.id));
        if out.iter().any(|e| e.id == id) || menus.iter().any(|m| same_keys(&m.trigger, &k.shortcut)) {
            continue;
        }
        let category = if k.category.trim().is_empty() { "Other".to_owned() } else { cut(&k.category) };
        let availability = match (source, k.enabled) {
            (_, false) => Availability::Disabled,
            (Source::Widget, true) => Availability::Focused,
            (_, true) => Availability::Available,
        };
        let mut keywords = key_words(&k.shortcut);
        keywords.push(category.clone());
        out.push(Entry {
            id,
            title: cut(&k.title),
            category,
            trigger: k.shortcut.clone(),
            source,
            availability,
            keywords,
        });
    }
    out
}

/// What the compositor answers before an app can: an app's entry for those
/// keys is marked, and a shell-made menu's is dropped, as that menu only
/// restates the compositor's chord (the Aizome list has it). Contextual
/// bindings leave the key to the apps they don't apply to.
pub fn resolve_conflicts(app: Vec<Entry>, desktop: &[Entry]) -> Vec<Entry> {
    let taken = |e: &Entry| {
        desktop.iter().any(|d| d.availability == Availability::Available && same_keys(&d.trigger, &e.trigger))
    };
    app.into_iter()
        .filter_map(|mut e| {
            if !taken(&e) {
                return Some(e);
            }
            if matches!(e.source, Source::FallbackMenu | Source::DesktopMenu) {
                return None;
            }
            e.availability = Availability::Shadowed;
            Some(e)
        })
        .collect()
}

/// `entries` for `query` and the modifiers held, under their headings, in
/// their own order. Typing wins over modifiers, so a capital doesn't narrow
/// the list under the search.
pub fn groups(entries: &[Entry], query: &str, held: Held, holding: ReferenceKey) -> Vec<Group> {
    let q = query.trim();
    let keep: Vec<bool> = if q.is_empty() {
        entries.iter().map(|e| !held.narrows(holding) || held.starts(&e.trigger)).collect()
    } else {
        let candidates: Vec<Candidate> = entries
            .iter()
            .map(|e| Candidate { title: e.title.clone(), keywords: e.keywords.clone(), boost: 0 })
            .collect();
        let mut found = vec![false; entries.len()];
        for r in rank(&mut Query::new(q), &candidates, usize::MAX) {
            found[r.index] = true;
        }
        found
    };
    let mut out: Vec<Group> = Vec::new();
    for (e, _) in entries.iter().zip(&keep).filter(|(_, k)| **k) {
        match out.iter_mut().find(|g| g.category == e.category) {
            Some(g) => g.rows.push(e.clone()),
            None => out.push(Group { category: e.category.clone(), rows: vec![e.clone()] }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::Action;
    use crate::menus::model::{Entry as MenuEntry, sc};

    fn binding(chord: (bool, bool, bool, bool), key: &str, action: &str, owner: BindingOwner) -> KeyBinding {
        let (ctrl, alt, shift, logo) = chord;
        KeyBinding {
            ctrl,
            alt,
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

    const LOGO: (bool, bool, bool, bool) = (false, false, false, true);
    const CTRL_LOGO: (bool, bool, bool, bool) = (true, false, false, true);
    const SHIFT_LOGO: (bool, bool, bool, bool) = (false, false, true, true);

    fn desktop() -> Vec<Entry> {
        desktop_entries(&[
            binding(LOGO, "space", "palette", BindingOwner::Shell),
            binding(LOGO, "h", "hide-app", BindingOwner::Compositor),
            binding(SHIFT_LOGO, "4", "screenshot-area", BindingOwner::Compositor),
            binding(CTRL_LOGO, "Up", "overview", BindingOwner::Compositor),
            binding((false, false, false, false), "XF86AudioMute", "mute", BindingOwner::Shell),
        ])
    }

    fn menu(items: Vec<MenuEntry>) -> Menu {
        Menu::new("Edit", items)
    }

    fn item(label: &str, id: u64, s: proto::Shortcut) -> MenuEntry {
        MenuEntry::action(label, Action::None).shortcut(s).with_id(id)
    }

    fn help(id: &str, title: &str, s: proto::Shortcut) -> proto::KeyHelp {
        proto::KeyHelp { id: id.into(), title: title.into(), category: "Viewing".into(), shortcut: s, enabled: true }
    }

    #[test]
    fn described_keys_yield_to_the_menus_and_say_what_they_are() {
        let menus = app_entries("a", &[menu(vec![item("Save", 1, sc("❖", "S"))])], Source::AppMenu);
        let list = [help("save", "Save Too", sc("❖", "S")), help("next", "Next Photo", sc("", "Right"))];
        let e = described_entries("a", &list, Source::AppRegistered, &menus);
        assert_eq!(e.len(), 1, "the menu has ❖S");
        assert_eq!((e[0].title.as_str(), e[0].availability), ("Next Photo", Availability::Available));
        assert_eq!(e[0].id, "app:a:registered:next");
        let w = described_entries("a", &[help("Text/left", "Back a Word", sc("⌥", "Left"))], Source::Widget, &menus);
        assert_eq!(w[0].availability, Availability::Focused, "not the same as a registered command");
    }

    #[test]
    fn a_described_key_the_compositor_takes_says_so() {
        let d = desktop();
        let e = described_entries("a", &[help("h", "Highlight", sc("❖", "H"))], Source::AppRegistered, &[]);
        assert_eq!(resolve_conflicts(e, &d)[0].availability, Availability::Shadowed);
    }

    #[test]
    fn keysyms_become_the_keys_menus_use() {
        assert_eq!(key_of_keysym("bracketleft"), "[");
        assert_eq!(key_of_keysym("h"), "H");
        assert_eq!(key_of_keysym("Return"), "Enter");
        assert_eq!(key_of_keysym("XF86AudioMute"), "XF86AudioMute");
    }

    #[test]
    fn caps_use_aizomes_glyphs_and_order() {
        assert_eq!(keycaps(&sc("⌃⇧❖", "Up")), ["⌃", "⇧", "❖", "↑"]);
        assert_eq!(key_cap("Enter"), "↩");
        assert_eq!(key_cap("XF86AudioRaiseVolume"), "Volume +");
        assert_eq!(key_cap("XF86Switch_VT_3"), "Console 3");
        assert_eq!(key_cap("F10"), "F10");
    }

    #[test]
    fn identity_is_the_action_or_item_not_the_title() {
        let id =
            |label: &str| app_entries("a", &[menu(vec![item(label, 7, sc("❖", "S"))])], Source::AppMenu)[0].id.clone();
        assert_eq!(id("Save"), id("Save As Draft"));
        let d = desktop();
        assert!(d.iter().any(|e| e.id == "desktop:overview:⌃❖Up"));
    }

    #[test]
    fn disabled_items_stay_listed_and_items_without_keys_dont() {
        let m = menu(vec![
            item("Copy", 1, sc("❖", "C")).enabled(false),
            MenuEntry::action("About", Action::None).with_id(2),
        ]);
        let e = app_entries("a", &[m], Source::AppMenu);
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].availability, Availability::Disabled);
        assert_eq!(e[0].category, "Edit");
    }

    #[test]
    fn duplicates_and_floods_are_bounded() {
        let dup = menu(vec![item("A", 1, sc("❖", "A")), item("B", 1, sc("❖", "B"))]);
        assert_eq!(app_entries("a", &[dup], Source::AppMenu).len(), 1);
        let flood: Vec<MenuEntry> = (0..2000).map(|i| item("x", i, sc("❖", "X"))).collect();
        assert_eq!(app_entries("a", &[menu(flood)], Source::AppMenu).len(), MAX_APP_ENTRIES);
    }

    #[test]
    fn app_text_is_cut_and_stripped() {
        let long = "x".repeat(5000);
        let e = app_entries("a", &[menu(vec![item(&format!("a\nb{long}"), 1, sc("❖", "A"))])], Source::AppMenu);
        assert_eq!(e[0].title.chars().count(), MAX_TEXT);
        assert!(e[0].title.starts_with("ab"));
    }

    #[test]
    fn the_compositor_shadows_an_apps_keys_and_absorbs_a_fallback_menus() {
        let d = desktop();
        let app = app_entries(
            "a",
            &[menu(vec![item("Hide", 1, sc("❖", "H")), item("Save", 2, sc("❖", "S"))])],
            Source::AppMenu,
        );
        let app = resolve_conflicts(app, &d);
        assert_eq!(app[0].availability, Availability::Shadowed);
        assert_eq!(app[1].availability, Availability::Available);
        let fallback = app_entries("a", &[menu(vec![item("Hide", 1, sc("❖", "H"))])], Source::FallbackMenu);
        assert!(resolve_conflicts(fallback, &d).is_empty(), "the Aizome list has it");
    }

    #[test]
    fn contextual_bindings_dont_shadow() {
        let mut quit = binding(LOGO, "q", "terminal-quit", BindingOwner::Compositor);
        quit.context = Some(BindingContext::Terminal);
        let d = desktop_entries(&[quit]);
        assert_eq!(d[0].availability, Availability::Contextual("In terminals"));
        let app = app_entries("a", &[menu(vec![item("Quit", 1, sc("❖", "Q"))])], Source::AppMenu);
        assert_eq!(resolve_conflicts(app, &d)[0].availability, Availability::Available);
    }

    #[test]
    fn search_finds_words_the_title_doesnt_use() {
        let d = desktop();
        let found = groups(&d, "capture", Held::default(), ReferenceKey::Super);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].rows[0].title, "Screenshot of an Area");
        assert!(
            groups(&d, "mission control", Held::default(), ReferenceKey::Super)[0].rows[0].title.contains("Overview")
        );
        assert!(groups(&d, "zzzz", Held::default(), ReferenceKey::Super).is_empty());
    }

    #[test]
    fn search_matches_keys_and_modifier_names() {
        let d = desktop();
        let titles = |q: &str| -> Vec<String> {
            groups(&d, q, Held::default(), ReferenceKey::Super)
                .into_iter()
                .flat_map(|g| g.rows)
                .map(|e| e.title)
                .collect()
        };
        assert!(titles("❖Space").contains(&"Command Palette".to_owned()));
        assert!(titles("ctrl").contains(&"Desks Overview".to_owned()));
    }

    #[test]
    fn modifiers_narrow_to_what_they_start_and_super_alone_doesnt() {
        let d = desktop();
        let count = |h: Held| groups(&d, "", h, ReferenceKey::Super).iter().map(|g| g.rows.len()).sum::<usize>();
        assert_eq!(count(Held::default()), d.len());
        assert_eq!(count(Held { logo: true, ..Default::default() }), d.len());
        assert_eq!(count(Held { logo: true, shift: true, ..Default::default() }), 1);
        assert_eq!(count(Held { logo: true, ctrl: true, ..Default::default() }), 1);
        assert_eq!(count(Held { logo: true, alt: true, ..Default::default() }), 0);
        // Typing wins.
        let typing = groups(&d, "palette", Held { shift: true, ..Default::default() }, ReferenceKey::Super);
        assert_eq!(typing[0].rows[0].title, "Command Palette");
    }

    #[test]
    fn whichever_modifier_holds_it_open_doesnt_narrow_it() {
        let d = desktop();
        let count = |h: Held, k| groups(&d, "", h, k).iter().map(|g| g.rows.len()).sum::<usize>();
        let ctrl = Held { ctrl: true, ..Default::default() };
        assert_eq!(count(ctrl, ReferenceKey::Ctrl), d.len(), "⌃ holds it open");
        assert_eq!(count(ctrl, ReferenceKey::Super), 1, "⌃ is an extra here");
        let logo = Held { logo: true, ..Default::default() };
        assert_eq!(count(logo, ReferenceKey::Off), 4, "pinned, ❖ narrows to what ❖ starts");
    }

    #[test]
    fn headings_keep_aizomes_order() {
        let headings: Vec<String> =
            groups(&desktop(), "", Held::default(), ReferenceKey::Super).into_iter().map(|g| g.category).collect();
        assert_eq!(headings, ["Find & Launch", "Windows", "Desks", "Capture", "Hardware Keys"]);
    }

    #[test]
    fn a_global_shortcut_says_whose_it_is() {
        let mut b = binding((true, true, false, false), "m", "global:org.example.Chat:mute", BindingOwner::App);
        b.label = Some("Mute".into());
        b.app_id = Some("org.example.Chat".into());
        let d = desktop_entries(&[b]);
        assert_eq!(d[0].title, "Mute (org.example.Chat)");
        assert_eq!((d[0].category.as_str(), d[0].source), (GLOBAL, Source::GlobalPortal));
    }

    #[test]
    fn an_action_this_version_doesnt_know_is_still_shown() {
        let d = desktop_entries(&[binding(LOGO, "k", "some-new-thing", BindingOwner::Compositor)]);
        assert_eq!((d[0].title.as_str(), d[0].category.as_str()), ("some new thing", "Other"));
    }
}
