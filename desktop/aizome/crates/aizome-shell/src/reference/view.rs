//! The keyboard reference as it draws: a search field over the app's
//! shortcuts and Aizome's, side by side when they fit.

use aizome_kit::element::Element;
use aizome_kit::layout::{Align, Rect, Size};
use aizome_kit::widget::SemanticRole;
use aizome_kit::{Layoutable, Length, column, row, scroll, stack};
use aizome_theme::typeface;

use super::catalog::{Availability, Entry, Group, keycaps};
use crate::look;
use crate::widgets::drawn::{around, drawn};
use crate::widgets::field::field;

/// The hard shadow, right and below, inside the surface.
pub const SHADOW: f64 = 3.0;
// Heights, in points: the search row, the hints along the bottom, a list's
// title, a category's heading, a row and a keycap.
const QUERY: f64 = 52.0;
const FOOTER: f64 = 34.0;
const COLUMN_HEAD: f64 = 44.0;
const HEAD: f64 = 30.0;
const ROW: f64 = 30.0;
const CAP: f64 = 22.0;
/// Below this the columns go one over the other.
const TWO_COLUMNS: f64 = 720.0;

/// What the reference's elements say.
#[derive(Clone, Debug, PartialEq)]
pub enum ReferenceMsg {
    Query(String),
}

/// Everything it shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReferenceView {
    pub query: String,
    pub app_name: String,
    /// What to say of the app's list when it isn't the app's own word.
    pub app_note: Option<String>,
    pub app: Vec<Group>,
    /// What to say when Aizome's list isn't known.
    pub desktop_note: Option<String>,
    pub desktop: Vec<Group>,
    pub pinned: bool,
    /// The modifier that's holding it open.
    pub hold_glyph: &'static str,
}

/// The surface's size on a display of this logical size, with its shadow.
pub fn size(display: Size) -> Size {
    let w = (display.width - 48.0).clamp(320.0, 1120.0);
    let h = (display.height - 64.0).clamp(240.0, 780.0);
    Size::new(w + SHADOW, h + SHADOW)
}

/// A sentence in a list: what it can't say, or why it's empty.
fn note(text: String) -> Element<ReferenceMsg> {
    let label = text.clone();
    drawn(0.0, 40.0, text.clone(), move |cx| {
        let t = cx.theme();
        let mut s = look::ui(12.5, typeface::WEIGHT_REGULAR, t.text3());
        s.wrap = aizome_kit::sidestep_ui::Wrap::Words;
        let b = cx.bounds();
        cx.draw_text_in(&text, &s, Rect::new(16.0, 0.0, b.x1 - 16.0, b.y1), Align::Start);
    })
    .text(label, SemanticRole::Label)
    .into()
}

/// A list's title: the app's name, or Aizome.
fn column_head(title: String) -> Element<ReferenceMsg> {
    let label = title.clone();
    drawn(0.0, COLUMN_HEAD, title.clone(), move |cx| {
        let t = cx.theme();
        let s = look::ui(17.0 * t.metrics.factor, typeface::WEIGHT_BOLD, t.text());
        cx.draw_text_in(&title, &s, Rect::new(16.0, 8.0, cx.bounds().x1 - 16.0, COLUMN_HEAD), Align::Start);
    })
    .text(label, SemanticRole::Label)
    .into()
}

/// A category's heading, in Aizome's mono capitals.
fn heading(category: String) -> Element<ReferenceMsg> {
    let label = category.clone();
    let upper = category.to_uppercase();
    drawn(0.0, HEAD, category, move |cx| {
        let t = cx.theme();
        let mut s = look::mono(10.5, typeface::WEIGHT_BOLD, t.text3());
        s.letter_spacing = 10.5 * 0.14;
        cx.draw_text_in(&upper, &s, Rect::new(16.0, 10.0, cx.bounds().x1 - 16.0, HEAD), Align::Start);
    })
    .text(label, SemanticRole::Label)
    .into()
}

/// The words after a title, when where it applies needs saying. A disabled
/// row is only dimmed, and a focused widget's says so by its heading.
fn availability_note(a: Availability) -> Option<&'static str> {
    match a {
        Availability::Available | Availability::Disabled | Availability::Focused => None,
        Availability::Contextual(where_) => Some(where_),
        Availability::Shadowed => Some("Aizome's"),
    }
}

/// A shortcut: its action at the left and its keycaps at the right. It has
/// no click: the reference only shows.
fn entry_row(e: &Entry) -> Element<ReferenceMsg> {
    let (title, availability) = (e.title.clone(), e.availability);
    let caps = keycaps(&e.trigger);
    let label = format!("{} {}", e.title, caps.concat());
    drawn(0.0, ROW, (title.clone(), caps.clone(), availability), move |cx| {
        let t = cx.theme();
        let b = cx.bounds();
        let dim = matches!(availability, Availability::Disabled | Availability::Shadowed);
        let (fg, cap_fg) = if dim { (t.text3(), t.faint()) } else { (t.text(), t.text2()) };
        // The keycaps, against the right edge.
        let ks = look::mono(12.0, typeface::WEIGHT_REGULAR, cap_fg);
        let widths: Vec<f64> =
            caps.iter().map(|k| (cx.layout_text(k, &ks, None).size().width + 12.0).max(CAP).ceil()).collect();
        let total: f64 = widths.iter().sum::<f64>() + 3.0 * widths.len().saturating_sub(1) as f64;
        let top = ((ROW - CAP) / 2.0).round();
        let mut x = b.x1 - 16.0 - total;
        let left = x;
        for (k, w) in caps.iter().zip(&widths) {
            let r = Rect::new(x, top, x + w, top + CAP);
            look::keycap(cx.canvas, t, r);
            cx.draw_text_in(k, &ks, Rect::new(r.x0, r.y0, r.x1, r.y1 - 1.0), Align::Center);
            x += w + 3.0;
        }
        // The action, then where it applies.
        let mut s = look::ui(13.5 * t.metrics.factor, typeface::WEIGHT_REGULAR, fg);
        s.wrap = aizome_kit::sidestep_ui::Wrap::None;
        let room = Rect::new(16.0, 0.0, left - 10.0, ROW);
        let w = cx.draw_text_in(&title, &s, room, Align::Start);
        if let Some(n) = availability_note(availability) {
            let ns = look::ui(11.5 * t.metrics.factor, typeface::WEIGHT_REGULAR, t.text3());
            cx.draw_text_in(n, &ns, Rect::new(16.0 + w + 8.0, 0.0, left - 10.0, ROW), Align::Start);
        }
    })
    .text(label, SemanticRole::ListItem)
    .into()
}

/// One list, under its title.
fn side(title: String, note_text: Option<String>, groups: &[Group], query: &str) -> Element<ReferenceMsg> {
    let mut items = vec![column_head(title)];
    items.extend(note_text.map(note));
    for g in groups {
        items.push(heading(g.category.clone()));
        items.extend(g.rows.iter().map(entry_row));
    }
    if groups.is_empty() && !query.trim().is_empty() {
        items.push(note("Nothing here matches.".to_owned()));
    }
    column(items).width(Length::Fill).into()
}

/// The reference, in a surface of `size`.
pub fn view(v: &ReferenceView, size: Size) -> Element<ReferenceMsg> {
    let (w, h) = (size.width - SHADOW, size.height - SHADOW);
    let prompt = drawn(26.0, QUERY - 1.0, "prompt", |cx| {
        let t = cx.theme();
        cx.draw_text_in("❖", &look::mono(18.0, typeface::WEIGHT_REGULAR, t.focus()), cx.bounds(), Align::Start);
    });
    let q = field(&v.query, |t| look::ui(18.0 * t.metrics.factor, typeface::WEIGHT_MEDIUM, t.text()))
        .placeholder("Search shortcuts…")
        .height(QUERY - 1.0)
        .on_change(ReferenceMsg::Query);
    let top = row(vec![prompt.into(), Element::from(q).id("reference-query").width(Length::Fill)]).spacing(10.0);
    let top = around(top, [0.0, 20.0, 1.0, 20.0], Size::new(w, QUERY), "reference-top", |cx| {
        let t = cx.theme();
        let b = cx.bounds();
        cx.canvas.fill_rect(Rect::new(0.0, b.y1 - 1.0, b.x1, b.y1), t.line());
    });
    let app = side(v.app_name.clone(), v.app_note.clone(), &v.app, &v.query);
    let desktop = side("Aizome".to_owned(), v.desktop_note.clone(), &v.desktop, &v.query);
    let columns: Element<ReferenceMsg> = if w >= TWO_COLUMNS {
        row(vec![app, desktop]).align(Align::Start).width(w - 2.0).into()
    } else {
        column(vec![app, desktop]).width(w - 2.0).into()
    };
    let body = scroll(columns).width(w - 2.0).height((h - QUERY - FOOTER - 2.0).max(1.0));
    let hint = if v.pinned {
        "esc closes".to_owned()
    } else {
        format!("let go of {} to close · type to keep it open", v.hold_glyph)
    };
    let footer = drawn(w - 2.0, FOOTER, hint.clone(), move |cx| {
        let t = cx.theme();
        let b = cx.bounds();
        cx.canvas.fill_rect(Rect::new(0.0, 0.0, b.x1, 1.0), t.line());
        let s = look::ui(12.0, typeface::WEIGHT_REGULAR, t.text3());
        cx.draw_text_in(&hint, &s, Rect::new(18.0, 1.0, b.x1 - 18.0, b.y1), Align::Start);
        cx.draw_text_in(
            "Shortcuts the app and Aizome have registered",
            &s,
            Rect::new(18.0, 1.0, b.x1 - 18.0, b.y1),
            Align::End,
        );
    });
    let content = column(vec![top.into(), body.into(), footer.into()]).width(w);
    let frame = around(content, [1.0, 1.0, 1.0, 1.0], Size::new(w, h), "reference-frame", |cx| {
        let t = cx.theme();
        look::panel(cx.canvas, t, cx.bounds());
    });
    stack(vec![
        drawn(w + SHADOW, h + SHADOW, ("reference-shadow", w as i64, h as i64), move |cx| {
            let t = cx.theme();
            look::shadow(cx.canvas, t, Rect::new(0.0, 0.0, w, h));
        })
        .into(),
        frame.into(),
    ])
    .into()
}
