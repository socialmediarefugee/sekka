//! What keys do, told to the shell's keyboard reference: the commands an
//! app answers outside its menus ([`Program::keys`](crate::Program::keys)),
//! and what the focused widget answers ([`Widget::key_help`]). Descriptions
//! only: nothing here receives a key, and each list sits beside the code
//! that does, so it says only what that widget actually does as built.
//!
//! The Edit menu's keys aren't here: the menus already list them.
//!
//! [`Widget::key_help`]: crate::widget::Widget::key_help

use crate::menu::{Shortcut, ShortcutKey as K};

/// A key an app answers outside its menus.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyCommand {
    /// Stays the same while the command does, whatever its title says.
    pub id: String,
    pub title: String,
    /// The heading it's listed under.
    pub category: String,
    pub shortcut: Shortcut,
    /// False while it would do nothing; it stays listed.
    pub enabled: bool,
}

impl KeyCommand {
    /// A command, enabled, with its stable id, heading, title and key.
    pub fn new(
        id: impl Into<String>,
        category: impl Into<String>,
        title: impl Into<String>,
        shortcut: Shortcut,
    ) -> Self {
        KeyCommand { id: id.into(), title: title.into(), category: category.into(), shortcut, enabled: true }
    }

    /// Whether it would do anything now. Disabled, it stays listed, greyed.
    pub fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }
}

/// A key the focused widget (or its window) answers now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyHint {
    pub id: &'static str,
    /// What it's a key of: the heading it's listed under.
    pub area: &'static str,
    pub title: &'static str,
    pub shortcut: Shortcut,
}

/// A key with no modifiers.
fn plain(key: K) -> Shortcut {
    Shortcut { key, command: false, shift: false, alt: false, ctrl: false }
}

/// ❖ and a key.
fn cmd(key: K) -> Shortcut {
    Shortcut { command: true, ..plain(key) }
}

/// ⌥ and a key.
fn alt(key: K) -> Shortcut {
    Shortcut { alt: true, ..plain(key) }
}

/// ⇧ and a key.
fn shift(key: K) -> Shortcut {
    Shortcut { shift: true, ..plain(key) }
}

/// One key's description.
fn hint(id: &'static str, area: &'static str, title: &'static str, shortcut: Shortcut) -> KeyHint {
    KeyHint { id, area, title, shortcut }
}

/// The caret keys a single line and a whole editor share.
fn caret(area: &'static str) -> Vec<KeyHint> {
    vec![
        hint("word-left", area, "Back a Word", alt(K::Left)),
        hint("word-right", area, "Forward a Word", alt(K::Right)),
        hint("line-start", area, "Start of Line", cmd(K::Left)),
        hint("line-end", area, "End of Line", cmd(K::Right)),
        hint("extend-left", area, "Extend Selection Left", shift(K::Left)),
        hint("extend-right", area, "Extend Selection Right", shift(K::Right)),
    ]
}

/// The keys that delete more than a character, in anything that can be
/// edited.
fn deleting(area: &'static str) -> Vec<KeyHint> {
    vec![
        hint("delete-word-back", area, "Delete Previous Word", alt(K::Backspace)),
        hint("delete-to-start", area, "Delete to Start of Line", cmd(K::Backspace)),
        hint("delete-word-forward", area, "Delete Next Word", alt(K::Delete)),
    ]
}

/// A text field. `editable`: it takes typing; `submits`: Return does
/// something; `clears`: Escape empties it (a search field with text in it).
pub fn text_field(editable: bool, submits: bool, clears: bool) -> Vec<KeyHint> {
    const A: &str = "Text Field";
    let mut v = caret(A);
    v.push(hint("start", A, "Start of Text", plain(K::Home)));
    v.push(hint("end", A, "End of Text", plain(K::End)));
    if editable {
        v.extend(deleting(A));
    }
    if submits {
        v.push(hint("submit", A, "Submit", plain(K::Enter)));
    }
    if clears {
        v.push(hint("clear", A, "Clear", plain(K::Escape)));
    }
    v
}

/// A text editor.
pub fn text_editor(editable: bool) -> Vec<KeyHint> {
    const A: &str = "Text Editor";
    let mut v = caret(A);
    v.extend([
        hint("doc-start", A, "Start of Document", cmd(K::Up)),
        hint("doc-end", A, "End of Document", cmd(K::Down)),
        hint("line-home", A, "Start of Line", plain(K::Home)),
        hint("line-finish", A, "End of Line", plain(K::End)),
        hint("page-up", A, "Page Up", plain(K::PageUp)),
        hint("page-down", A, "Page Down", plain(K::PageDown)),
    ]);
    if editable {
        v.extend(deleting(A));
        v.extend([
            hint("newline", A, "New Line", plain(K::Enter)),
            hint("indent", A, "Indent", plain(K::Tab)),
            hint("outdent", A, "Outdent", shift(K::Tab)),
            hint("delete-line", A, "Delete to End of Line", Shortcut { ctrl: true, ..plain(K::Char('k')) }),
        ]);
    }
    v
}

/// Rows of a list or table. `multi`: more than one can be selected;
/// `activates`: Return opens the row.
pub fn rows(area: &'static str, multi: bool, activates: bool) -> Vec<KeyHint> {
    let mut v = vec![
        hint("previous", area, "Previous Row", plain(K::Up)),
        hint("next", area, "Next Row", plain(K::Down)),
        hint("first", area, "First Row", plain(K::Home)),
        hint("last", area, "Last Row", plain(K::End)),
        hint("page-up", area, "Page Up", plain(K::PageUp)),
        hint("page-down", area, "Page Down", plain(K::PageDown)),
    ];
    if multi {
        v.push(hint("extend-up", area, "Extend Selection Up", shift(K::Up)));
        v.push(hint("extend-down", area, "Extend Selection Down", shift(K::Down)));
    }
    if activates {
        v.push(hint("activate", area, "Open", plain(K::Enter)));
    }
    v
}

/// A tree: rows, and branches that open and close. Return opens the row
/// when there's something to open it with, else opens the branch.
pub fn tree(multi: bool, activates: bool) -> Vec<KeyHint> {
    const A: &str = "Tree";
    let mut v = rows(A, multi, false);
    v.push(hint("expand", A, "Expand", plain(K::Right)));
    v.push(hint("collapse", A, "Collapse or Go to Parent", plain(K::Left)));
    v.push(hint("activate", A, if activates { "Open" } else { "Expand or Collapse" }, plain(K::Enter)));
    v
}

/// A slider that can be moved.
pub fn slider() -> Vec<KeyHint> {
    const A: &str = "Slider";
    vec![
        hint("less", A, "Less", plain(K::Left)),
        hint("more", A, "More", plain(K::Right)),
        hint("much-less", A, "Much Less", plain(K::PageDown)),
        hint("much-more", A, "Much More", plain(K::PageUp)),
        hint("min", A, "Least", plain(K::Home)),
        hint("max", A, "Most", plain(K::End)),
    ]
}

/// A stepper that can be changed. Left and Right do the same as Down and
/// Up; only the pair people reach for is listed.
pub fn stepper() -> Vec<KeyHint> {
    const A: &str = "Stepper";
    vec![hint("up", A, "Increase", plain(K::Up)), hint("down", A, "Decrease", plain(K::Down))]
}

/// A segmented control.
pub fn segmented() -> Vec<KeyHint> {
    const A: &str = "Choice";
    vec![hint("previous", A, "Previous Choice", plain(K::Left)), hint("next", A, "Next Choice", plain(K::Right))]
}

/// A pop-up button, while closed: once open, the menu has the keys.
pub fn dropdown() -> Vec<KeyHint> {
    const A: &str = "Pop-up Menu";
    vec![
        hint("open-down", A, "Open", plain(K::Down)),
        hint("open-up", A, "Open", plain(K::Up)),
        hint("open-space", A, "Open", plain(K::Space)),
    ]
}

/// A button, switch or checkbox.
pub fn activates(area: &'static str, title: &'static str) -> Vec<KeyHint> {
    vec![hint("space", area, title, plain(K::Space)), hint("return", area, title, plain(K::Enter))]
}

/// Moving between a window's controls.
pub fn focus() -> Vec<KeyHint> {
    const A: &str = "Moving Around";
    vec![
        hint("next-control", A, "Next Control", plain(K::Tab)),
        hint("previous-control", A, "Previous Control", shift(K::Tab)),
    ]
}

/// The buttons a dialog answers keys with.
pub fn dialog(cancels: bool, confirms: bool) -> Vec<KeyHint> {
    const A: &str = "Dialog";
    let mut v = Vec::new();
    if cancels {
        v.push(hint("cancel", A, "Cancel", plain(K::Escape)));
    }
    if confirms {
        v.push(hint("confirm", A, "Confirm", plain(K::Enter)));
    }
    v
}
