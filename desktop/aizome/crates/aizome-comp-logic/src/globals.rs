//! Global shortcuts apps were given through the portal. The list is the
//! core's, as it outlives a reload and each is tied to a connection; which
//! chords are free, and which one a key is, are decided here beside the
//! system's table. The system always comes first.

use aizome_comp_core::aizome_ipc::{BindingOwner, Event, GlobalShortcut, KeyBinding};
use aizome_comp_core::input::{GlobalBinding, core_key_bindings};
use smithay::input::keyboard::{Keycode, Keysym, keysyms};

use crate::bindings::{Chord, Mods, lower, parse_chord};
use crate::prelude::*;

/// Whether a chord may be given to an app: it needs ❖, ⌃ or ⌥, or a key
/// nothing types with. A letter on its own would take typing away.
fn is_a_shortcut(c: &Chord) -> bool {
    let raw = c.sym.raw();
    c.mods.ctrl || c.mods.alt || c.mods.logo || (keysyms::KEY_F1..=keysyms::KEY_F35).contains(&raw)
}

/// Whether the core keeps this chord for itself: it decides those keys
/// before the logic is asked, so a shortcut on one could never fire.
fn is_core_key(c: &Chord) -> bool {
    core_key_bindings().iter().any(|b| {
        (b.ctrl, b.alt, b.shift, b.logo) == (c.mods.ctrl, c.mods.alt, c.mods.shift, c.mods.logo)
            && parse_chord(&b.key).is_some_and(|k| k.sym == c.sym)
    })
}

/// A held shortcut's chord. The core stores its trigger as written, since
/// parsing chords is the logic's, and the logic can be reloaded under it.
fn chord_of(g: &GlobalBinding) -> Option<Chord> {
    parse_chord(&g.shortcut.trigger)
}

/// What of `wanted` can be had: a real chord, not the system's, and not
/// already another's.
pub fn acceptable(st: &State, wanted: Vec<GlobalShortcut>) -> Vec<GlobalShortcut> {
    let mut taken: Vec<Chord> = st.az.global_shortcuts.iter().filter_map(chord_of).collect();
    let mut out = Vec::new();
    for s in wanted {
        let Some(chord) = parse_chord(&s.trigger) else { continue };
        if !is_a_shortcut(&chord) || is_core_key(&chord) || st.lg.r().bindings.has(&chord) || taken.contains(&chord) {
            continue;
        }
        taken.push(chord);
        out.push(s);
    }
    out
}

/// A key went down: if it's a live global shortcut, its holder hears it.
pub fn fire(st: &mut State, keycode: Keycode, mods: Mods, syms: &[Keysym]) -> bool {
    let wanted: Vec<Chord> = syms.iter().map(|s| Chord { mods, sym: lower(*s) }).collect();
    let hit = st
        .az
        .global_shortcuts
        .iter()
        .find(|g| st.az.ipc.is_subscribed(g.conn) && chord_of(g).is_some_and(|c| wanted.contains(&c)))
        .cloned();
    let Some(g) = hit else { return false };
    st.az.ipc.emit_to(
        g.conn,
        &Event::GlobalShortcut { session: g.session.clone(), id: g.shortcut.id.clone(), pressed: true },
    );
    st.az.global_held.insert(keycode, (g.conn, g.session, g.shortcut.id));
    true
}

/// The live ones, for the binding list.
pub fn listed(st: &State) -> Vec<KeyBinding> {
    st.az
        .global_shortcuts
        .iter()
        .filter(|g| st.az.ipc.is_subscribed(g.conn))
        .filter_map(|g| {
            let c = chord_of(g)?;
            Some(KeyBinding {
                ctrl: c.mods.ctrl,
                alt: c.mods.alt,
                shift: c.mods.shift,
                logo: c.mods.logo,
                key: smithay::input::keyboard::xkb::keysym_get_name(c.sym),
                action: format!("global:{}:{}", g.app_id, g.shortcut.id),
                owner: BindingOwner::App,
                context: None,
                custom: false,
                label: Some(g.shortcut.description.clone()).filter(|d| !d.is_empty()),
                app_id: Some(g.app_id.clone()).filter(|a| !a.is_empty()),
            })
        })
        .collect()
}
