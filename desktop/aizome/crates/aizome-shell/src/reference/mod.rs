//! The keyboard reference: hold a modifier (❖, unless the settings choose
//! another) and see what the keyboard can do. Two
//! lists, the focused app's shortcuts and Aizome's. It only shows: a row
//! does nothing when clicked, and every key still belongs to its owner.
//!
//! The compositor watches for the hold and says `keyboard-reference-show`
//! and `-hide`; the `keyboard-reference` action opens it to stay, until
//! Escape, as does pressing the modifier chosen for that twice. Typing
//! while it's held keeps it open too.

pub mod catalog;
pub mod view;

use aizome_config::ReferenceKey;
use aizome_ipc::Request;
use aizome_kit::prelude::*;
use aizome_kit::sidestep_ui::{Key, KeyEvent, NamedKey};
use aizome_kit::{KeyboardInteractivity, Layer, LayerOptions};

use crate::shell::{Msg, Shell, Surface, layer};
use catalog::{Catalog, Held, Source};
use view::{ReferenceMsg, ReferenceView};

/// The layer surface's namespace: the compositor knows it by this.
pub const NAMESPACE: &str = "aizome-keyboard-reference";

/// The search field's id.
const QUERY_FIELD: &str = "reference-query";

/// What has the keys while the modifier holding it open is down.
pub const KEYS: &str = "reference-keys";

/// The reference while it shows.
#[derive(Clone, Debug)]
pub struct ReferenceState {
    pub window: WindowKey,
    /// It stays when the modifier is let go.
    pub pinned: bool,
    pub query: String,
    /// The search field has the keys. Until then a modifier is holding the
    /// reference open, and what's typed comes to [`KEYS`].
    pub field_has_keys: bool,
    pub held: Held,
    pub catalog: Catalog,
    pub size: Size,
}

/// What the reference hears.
#[derive(Clone, Debug)]
pub enum ReferenceEvent {
    Ui(ReferenceMsg),
    /// A key typed with the modifier held: it starts a search, and the
    /// reference stays.
    Type(String),
    Close,
}

/// A modifier's glyph.
fn glyph_of(key: ReferenceKey) -> &'static str {
    use aizome_theme::glyphs::{ALT, CONTROL, SHIFT, SUPER};
    match key {
        ReferenceKey::Off | ReferenceKey::Super => SUPER,
        ReferenceKey::Ctrl => CONTROL,
        ReferenceKey::Alt => ALT,
        ReferenceKey::Shift => SHIFT,
    }
}

/// What a key does in the reference (the keys the search field leaves).
/// Until the field has the keys, a character starts a search, whichever
/// modifier is holding the reference open.
pub fn key_event(k: &KeyEvent, field_has_keys: bool) -> Option<ReferenceEvent> {
    match &k.key {
        Key::Named(NamedKey::Escape) => Some(ReferenceEvent::Close),
        Key::Character(c) if !field_has_keys || k.modifiers.super_key() => Some(ReferenceEvent::Type(c.clone())),
        _ => None,
    }
}

impl Shell {
    /// Asks the compositor what its bindings are now.
    pub fn ask_key_bindings(&self) {
        self.ipc.ask(Request::KeyBindings, crate::shell::KEY_BINDINGS_TAG);
    }

    /// A binding that's the reference's; false if it's another's.
    pub fn reference_binding(&mut self, action: &str, cx: &mut Cx<Msg>) -> bool {
        match action {
            "keyboard-reference-show" => self.open_reference(false, cx),
            "keyboard-reference-hide" => match &mut self.reference {
                Some(r) if r.pinned => {
                    r.field_has_keys = true;
                    cx.focus(QUERY_FIELD);
                }
                Some(_) => self.close_reference(cx),
                None => {}
            },
            "keyboard-reference" => {
                if self.reference.is_some() {
                    self.close_reference(cx);
                } else {
                    self.open_reference(true, cx);
                }
            }
            _ => return false,
        }
        true
    }

    /// Show it on the display with the focus, where the keys are.
    pub fn open_reference(&mut self, pinned: bool, cx: &mut Cx<Msg>) {
        if self.reference.is_some() {
            return;
        }
        let Some((output, frame)) = self.focused_screen().map(|s| (s.output.id, s.output.frame)) else { return };
        self.ask_key_bindings();
        let size = view::size(Size::new(frame.width(), frame.height()));
        let opts =
            LayerOptions::new(Layer::Overlay, NAMESPACE).keyboard(KeyboardInteractivity::Exclusive).output(output);
        let window = cx.open_window(layer(opts, size.width, size.height, "Keyboard Reference"));
        self.surfaces.insert(window, Surface::Reference);
        let held = if pinned { Held::default() } else { Held::only(self.settings.keys.hold_modifier()) };
        self.reference = Some(ReferenceState {
            window,
            pinned,
            query: String::new(),
            field_has_keys: pinned,
            held,
            catalog: self.reference_catalog(),
            size,
        });
        // With a modifier down the field stays out of it: ❖A would select its text,
        // and the keys are a search being started.
        cx.focus(if pinned { QUERY_FIELD } else { KEYS });
    }

    /// Takes it down; the keyboard goes back to what had it.
    pub fn close_reference(&mut self, cx: &mut Cx<Msg>) {
        if let Some(r) = self.reference.take() {
            cx.close_window(r.window);
            self.surfaces.remove(&r.window);
        }
    }

    /// The modifiers held, as the compositor sees them.
    pub fn reference_modifiers(&mut self, held: Held) {
        if let Some(r) = &mut self.reference {
            r.held = held;
        }
    }

    /// What it heard from its elements and keys.
    pub fn reference_event(&mut self, e: ReferenceEvent, cx: &mut Cx<Msg>) {
        match e {
            ReferenceEvent::Close => self.close_reference(cx),
            ReferenceEvent::Type(text) => {
                if let Some(r) = &mut self.reference {
                    r.pinned = true;
                    r.query.push_str(&text);
                }
            }
            ReferenceEvent::Ui(ReferenceMsg::Query(q)) => {
                if let Some(r) = &mut self.reference {
                    r.query = q;
                }
            }
        }
    }

    /// What the reference lists now, from each list's owner.
    pub fn reference_catalog(&self) -> Catalog {
        let desktop = self.key_bindings.as_deref().map(catalog::desktop_entries);
        let focused = self.wm.focused_window();
        let (name, menus) = self.focused_menus();
        let published =
            focused.is_some_and(|w| self.registry.for_window(w.pid, &w.app_id).is_some_and(|c| !c.menus.is_empty()));
        let source = match (focused.is_some(), published) {
            (_, true) => Source::AppMenu,
            (true, false) => Source::FallbackMenu,
            (false, false) => Source::DesktopMenu,
        };
        let app_id = focused.map_or("aizome", |w| w.app_id.as_str());
        let mut app = catalog::app_entries(app_id, &menus, source);
        if let Some(c) = focused.and_then(|w| self.registry.for_window(w.pid, &w.app_id)) {
            let commands = catalog::described_entries(app_id, &c.key_commands, Source::AppRegistered, &app);
            let widget = catalog::described_entries(app_id, &c.key_focused, Source::Widget, &app);
            app.extend(commands);
            app.extend(widget);
        }
        let app = match &desktop {
            Some(d) => catalog::resolve_conflicts(app, d),
            None => app,
        };
        Catalog {
            app_name: Some(name),
            app_published: published,
            app,
            desktop_known: desktop.is_some(),
            desktop: desktop.unwrap_or_default(),
        }
    }

    /// After every update, while it shows: what it lists may have changed
    /// (another app focused, its menus, the bindings).
    pub fn keep_reference_current(&mut self) {
        if self.reference.is_none() {
            return;
        }
        let now = self.reference_catalog();
        if let Some(r) = &mut self.reference
            && r.catalog != now
        {
            r.catalog = now;
        }
    }

    /// What the reference in `r` shows.
    pub fn reference_view_of(&self, r: &ReferenceState) -> ReferenceView {
        let c = &r.catalog;
        // Opened to stay, nothing is holding it: ❖ narrows like the rest.
        let holding = if r.pinned { ReferenceKey::Off } else { self.settings.keys.hold_modifier() };
        let app_note = (!c.app_published && self.wm.focused_window().is_some()).then(|| {
            "This app doesn't tell Aizome its shortcuts, so only the window commands Aizome adds are listed.".to_owned()
        });
        ReferenceView {
            query: r.query.clone(),
            app_name: c.app_name.clone().unwrap_or_else(|| "Aizome".into()),
            app_note,
            app: catalog::groups(&c.app, &r.query, r.held, holding),
            desktop_note: (!c.desktop_known).then(|| "Aizome's shortcuts aren't available right now.".to_owned()),
            desktop: catalog::groups(&c.desktop, &r.query, r.held, holding),
            pinned: r.pinned,
            hold_glyph: glyph_of(self.settings.keys.hold_modifier()),
        }
    }
}
