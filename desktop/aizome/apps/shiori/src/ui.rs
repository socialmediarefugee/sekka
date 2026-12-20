//! What Shiori's windows show: the toolbar, the find bar, the sidebar
//! (the pages, or the document's contents), the pages themselves on
//! `sunk`, the sheets, and the menus.

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use aizome_kit::column;
use aizome_kit::draw;
use aizome_kit::element::MsgFn;
use aizome_kit::hash::PaintHasher;
use aizome_kit::layout::Constraints;
use aizome_kit::prelude::*;
use aizome_kit::sidestep_ui::PointerButton;
use aizome_kit::text::TextSpec;
use aizome_kit::widget::{
    Event, EventCx, Focusable, LayoutCx, PaintCx, SemanticAction, SemanticRole, Semantics, Status, Widget,
};

use crate::app::{Doc, Find, Hover, Load, Msg, Sheet, Shiori, outline_items};
use crate::appearance::{PageMode, ProtanAssist};
use crate::layout::Zoom;
use crate::protocol::Target;

/// The zoom pop-up's choices.
pub const ZOOM_CHOICES: [Zoom; 10] = [
    Zoom::FitWidth,
    Zoom::FitPage,
    Zoom::Fixed(0.5),
    Zoom::Fixed(0.75),
    Zoom::Fixed(1.0),
    Zoom::Fixed(1.25),
    Zoom::Fixed(1.5),
    Zoom::Fixed(2.0),
    Zoom::Fixed(3.0),
    Zoom::Fixed(4.0),
];

fn zoom_label(z: Zoom) -> String {
    match z {
        Zoom::FitWidth => "Fit Width".into(),
        Zoom::FitPage => "Fit Page".into(),
        Zoom::Fixed(f) => percent(f),
    }
}

pub fn percent(z: f64) -> String {
    format!("{:.0}%", z * 100.0)
}

pub fn window(app: &Shiori, w: WindowKey) -> Element<Msg> {
    let Some(d) = app.doc(w) else { return empty() };
    let pages = crate::pages::pages_area(app, d);
    // Full screen is the pages alone, and Find while it's open.
    let body: Element<Msg> = if d.sidebar && d.info().is_some() && !d.fullscreen {
        sidebar_layout(sidebar(app, d), pages).first_size(196.0).into()
    } else {
        pages
    };
    let mut parts = Vec::new();
    if !d.fullscreen {
        parts.push(top_bar(app, d));
    }
    if let Some(f) = &d.find {
        parts.push(find_bar(d, f));
    }
    parts.push(body);
    let escapable = d.find.is_some() || d.selection.is_some() || d.fullscreen;
    crate::pages::escapes(aizome_kit::widgets::layout::column(parts).into(), w, escapable)
}

/// A window with nothing open.
fn empty() -> Element<Msg> {
    let msg = column![
        icon(Icon::BookOpen).size(48.0).role(Role::Faint),
        text("No document").size(15.0).semibold().role(Role::Text2),
        text("Open a PDF with ❖O, or drop one here.").role(Role::Text3),
        space(8.0),
        button("Open…").on_press(Msg::OpenPanel),
    ]
    .spacing(8.0)
    .align(Align::Center);
    mouse_area(container(msg).center().width(Fill).height(Fill).fill(Tone::Sunk))
        .on_drop(|d| Msg::Open(d.urls.iter().filter_map(|u| file_path(u)).collect()))
        .key("empty")
        .into()
}

fn tool(icon: Icon, tip: &str, msg: Msg, enabled: bool) -> Element<Msg> {
    icon_button(icon).toolbar().on_press(msg).enabled(enabled).tooltip(tip).into()
}

fn top_bar(app: &Shiori, d: &Doc) -> Element<Msg> {
    let w = d.window;
    let open = d.info().is_some();
    let n = d.pages();
    let appearance = app.appearance(d);
    let dark = appearance.is_dark();
    let protan = appearance.protan;
    let mut labels: Vec<String> = ZOOM_CHOICES.iter().map(|z| zoom_label(*z)).collect();
    let selected = ZOOM_CHOICES.iter().position(|z| match (z, d.zoom) {
        (Zoom::Fixed(a), Zoom::Fixed(b)) => (a - b).abs() < 1e-6,
        (a, b) => *a == b,
    });
    let (selected, offset) = match selected {
        Some(i) => (i, 0usize),
        None => {
            labels.insert(0, percent(d.layout.zoom));
            (0, 1)
        }
    };
    // What's wrong, else where the link under the pointer goes, else a
    // copy under way, else the page: pressed, it asks which to go to.
    let link = match d.hover {
        Hover::Link { page, index } => d.links.get(&page).and_then(|l| l.get(index)).map(|l| link_label(&l.target)),
        _ => None,
    };
    let status: Element<Msg> = match (&d.load, &d.trouble, link, &d.copying) {
        (_, Some(t), _, _) => text(t.clone()).role(Role::Warning).into(),
        (_, None, Some(l), _) => text(l).role(Role::Text2).max_width(460.0).into(),
        (_, None, None, Some(c)) => {
            let left = c.missing.len();
            status_text(format!("Reading {left} {} to copy…", if left == 1 { "page" } else { "pages" }))
        }
        (Load::Open(_), None, None, None) => {
            button(format!("Page {} of {n} · {}", (d.current_page() + 1).min(n.max(1)), percent(d.layout.zoom)))
                .toolbar()
                .mono()
                .on_press(Msg::GoToPanel)
                .tooltip("Go to Page…  ⌥❖G")
                .id("page-number")
                .into()
        }
        (Load::Opening, ..) => status_text("Opening…"),
        _ => status_text(""),
    };
    toolbar(vec![
        icon_button(Icon::PanelLeft)
            .toolbar()
            .selected(d.sidebar)
            .enabled(open)
            .on_press(Msg::ToggleSidebar)
            .tooltip("Sidebar  ⌥❖S")
            .into(),
        toolbar_separator(),
        tool(Icon::ChevronUp, "Previous Page  ⌥❖↑", Msg::PreviousPage, open && d.current_page() > 0),
        tool(Icon::ChevronDown, "Next Page  ⌥❖↓", Msg::NextPage, open && d.current_page() + 1 < n),
        toolbar_separator(),
        tool(Icon::ZoomOut, "Zoom Out  ❖−", Msg::ZoomOut, open),
        dropdown(labels, selected)
            .compact()
            .enabled(open)
            .on_select(move |i| Msg::ZoomPick(w, i.wrapping_sub(offset)))
            .width(96.0)
            .into(),
        tool(Icon::ZoomIn, "Zoom In  ❖+", Msg::ZoomIn, open),
        toolbar_separator(),
        icon_button(Icon::Search)
            .toolbar()
            .selected(d.find.is_some())
            .enabled(open)
            .on_press(if d.find.is_some() { Msg::FindClose(w) } else { Msg::Find })
            .tooltip("Find  ❖F")
            .into(),
        toolbar_separator(),
        icon_button(Icon::Moon)
            .toolbar()
            .selected(dark)
            .enabled(open)
            .on_press(Msg::ToggleDarkPage)
            .tooltip(if dark { "Original Pages  ⇧❖D" } else { "Dark Pages  ⇧❖D" })
            .id("page-appearance")
            .into(),
        protan_toolbar_control(protan, open),
        spacer().into(),
        status,
        space(4.0),
    ])
}

fn protan_assist_menu(protan: ProtanAssist) -> Menu<Msg> {
    Menu::new("Protan Color Assist")
        .item(MenuItem::new("Off (0%)", Msg::SetProtanAssist(ProtanAssist::Off)).checked(protan == ProtanAssist::Off))
        .item(
            MenuItem::new("Mild (40%)", Msg::SetProtanAssist(ProtanAssist::Mild)).checked(protan == ProtanAssist::Mild),
        )
        .item(
            MenuItem::new("Moderate (70%)", Msg::SetProtanAssist(ProtanAssist::Moderate))
                .checked(protan == ProtanAssist::Moderate),
        )
        .item(
            MenuItem::new("Strong (100%)", Msg::SetProtanAssist(ProtanAssist::Strong))
                .checked(protan == ProtanAssist::Strong),
        )
        .separator()
        .item(MenuItem::new("Cycle Protan Assist", Msg::CycleProtanAssist).shortcut(Shortcut::cmd('P').alt().shift()))
        .item(MenuItem::new("Toggle Protan Assist", Msg::ToggleProtanAssist).shortcut(Shortcut::cmd('P').alt()))
}

/// Toolbar control and protan-accessible active indicator for Protan Color Assist.
///
/// When `Off` (0%), renders as a quiet toolbar icon button (`Icon::Eye`).
/// When active (`Mild` 40%, `Moderate` 70%, or `Strong` 100%), expands into a
/// high-contrast blue (`selection` / `on_selection`, preserved along the intact
/// S-cone axis under protanopia and protanomaly) filled indicator showing the
/// eye icon, explicit percentage (`Protan 40%` / `70%` / `100%`), and a 3-bar
/// ascending strength meter so every level is unmistakable without relying on
/// red/green color cues.
fn protan_toolbar_control(protan: ProtanAssist, enabled: bool) -> Element<Msg> {
    let tip = format!("Protan Color Assist: {} ({}%) — click to cycle  ⇧⌥❖P", protan.label(), protan.percent());
    let btn: Element<Msg> =
        Element::new(ProtanButton { protan, enabled, on_press: MsgFn::new(Msg::CycleProtanAssist) }, Vec::new())
            .tooltip(tip)
            .id("protan-assist");
    if enabled { context_menu(btn, protan_assist_menu(protan)).into() } else { btn }
}

struct ProtanButton {
    protan: ProtanAssist,
    enabled: bool,
    on_press: MsgFn,
}

impl ProtanButton {
    const ICON_SIZE: f64 = 14.0;
    const PAD_X: f64 = 7.0;
    const GAP_ICON: f64 = 5.0;
    const GAP_BARS: f64 = 6.0;
    const BAR_W: f64 = 3.0;
    const BAR_GAP: f64 = 2.0;
    const BARS_W: f64 = 3.0 * Self::BAR_W + 2.0 * Self::BAR_GAP;

    fn label_spec(t: &Theme, color: Color) -> TextSpec {
        let mut f = FontSpec::ui(t.metrics.small + 1.0);
        f.weight = 600.0;
        f.tabular = true;
        TextSpec::new(f, color)
    }

    fn face(t: &Theme, size: Size) -> Rect {
        let h = t.metrics.control_compact;
        let y0 = ((size.height - h) / 2.0).round();
        Rect::new(0.0, y0, size.width, y0 + h)
    }
}

impl Widget for ProtanButton {
    fn name(&self) -> &'static str {
        "protan-button"
    }

    fn layout(&mut self, cx: &mut LayoutCx, bc: Constraints) -> Size {
        let t = cx.theme();
        let h = t.metrics.control;
        if !self.protan.is_active() {
            return bc.constrain(Size::new(24.0, h));
        }
        // Size to the widest active label ("Protan 100%") so repeatedly clicking
        // to cycle 40% -> 70% -> 100% keeps the button width rock-steady.
        let spec = Self::label_spec(t, t.on_selection());
        let tw = cx.measure("Protan 100%", &spec).width.ceil();
        let w = (2.0 * Self::PAD_X + Self::ICON_SIZE + Self::GAP_ICON + tw + Self::GAP_BARS + Self::BARS_W).ceil();
        bc.constrain(Size::new(w, h))
    }

    fn paint(&self, cx: &mut PaintCx) {
        let t = cx.theme();
        let face = Self::face(t, cx.size());
        let (hover, pressed) = (cx.is_hovered() && self.enabled, cx.is_pressed() && self.enabled);

        if !self.protan.is_active() {
            let fg = if !self.enabled {
                t.faint()
            } else if pressed {
                draw::sunken(cx.canvas, t, face, t.sunk(), t.line2());
                t.text()
            } else if hover {
                draw::raised(cx.canvas, t, face, Some(t.hover(t.chrome())), t.line2());
                t.text()
            } else {
                t.text2()
            };
            let x = ((face.width() - Self::ICON_SIZE) / 2.0).round();
            let y = face.y0 + ((face.height() - Self::ICON_SIZE) / 2.0).round();
            Icon::Eye.draw(cx.canvas, Point::new(x, y), Self::ICON_SIZE, fg);
            return;
        }

        // Active (> 0%): protan-safe S-cone indigo-blue fill (`t.selection()`)
        // with high-contrast white/near-white (`t.on_selection()`) foreground,
        // icon, percentage label, and 3-step ascending strength bars.
        let fg = if !self.enabled {
            draw::border(cx.canvas, face, t.line(), 1.0);
            t.faint()
        } else {
            let base = t.selection();
            let fill = if pressed {
                base.mix(t.bevel_lo(), 0.25)
            } else if hover {
                base.mix(Color::WHITE, 0.10)
            } else {
                base
            };
            cx.canvas.fill_rect(face, fill);
            draw::border(cx.canvas, face, t.bevel_lo(), 1.0);
            if !pressed {
                draw::top(cx.canvas, face.inset(-1.0), Color::WHITE.with_alpha(0.18), 1.0);
            }
            t.on_selection()
        };

        let mut x = face.x0 + Self::PAD_X;
        let icon_y = face.y0 + ((face.height() - Self::ICON_SIZE) / 2.0).round();
        Icon::Eye.draw(cx.canvas, Point::new(x, icon_y), Self::ICON_SIZE, fg);
        x += Self::ICON_SIZE + Self::GAP_ICON;

        let bars_x = (face.x1 - Self::PAD_X - Self::BARS_W).round();
        if let Some(label) = self.protan.toolbar_label() {
            let spec = Self::label_spec(t, fg);
            cx.draw_text_in(label, &spec, Rect::new(x, face.y0, bars_x - Self::GAP_BARS, face.y1), Align::Start);
        }

        // 3 ascending bars (heights 5, 8, 11pt) bottom-aligned on whole points.
        let steps = self.protan.steps();
        let bottom = face.y0 + ((face.height() + 11.0) / 2.0).round();
        let dim = fg.with_alpha(0.28);
        for (i, bh) in [5.0, 8.0, 11.0].into_iter().enumerate() {
            let bx = bars_x + i as f64 * (Self::BAR_W + Self::BAR_GAP);
            let fill = if (i as u8) < steps { fg } else { dim };
            cx.canvas.fill_rect(Rect::new(bx, bottom - bh, bx + Self::BAR_W, bottom), fill);
        }
    }

    fn hash(&self, h: &mut PaintHasher) {
        h.add(&(self.protan, self.enabled));
    }

    fn hit(&self) -> bool {
        true
    }

    fn focusable(&self) -> Focusable {
        if self.enabled { Focusable::Tab } else { Focusable::No }
    }

    fn event(&mut self, cx: &mut EventCx, event: &Event) -> Status {
        match event {
            Event::PointerDown { button: PointerButton::Left, .. } if self.enabled => {
                cx.invalidate();
                Status::Handled
            }
            Event::PointerUp { pos, button: PointerButton::Left, .. } if self.enabled => {
                cx.invalidate();
                if cx.bounds().contains(*pos) {
                    cx.emit(&self.on_press);
                }
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }

    fn activate(&mut self, cx: &mut EventCx) -> bool {
        if self.enabled {
            cx.emit(&self.on_press);
            cx.invalidate();
            true
        } else {
            false
        }
    }

    fn semantics(&self) -> Option<Semantics> {
        Some(Semantics {
            role: SemanticRole::Button,
            label: Some(format!("Protan Color Assist: {} ({}%)", self.protan.label(), self.protan.percent())),
            value: Some(format!("{} ({}%)", self.protan.label(), self.protan.percent())),
            disabled: !self.enabled,
            selected: self.protan.is_active().then_some(true),
            actions: vec![SemanticAction::Click, SemanticAction::Focus],
            ..Default::default()
        })
    }

    fn text(&self) -> Option<&str> {
        self.protan.toolbar_label()
    }
}

/// Where a link goes, as the toolbar says while the pointer's over it.
pub fn link_label(t: &Target) -> String {
    match t {
        Target::Page { page, .. } => format!("Go to page {}", page + 1),
        Target::Uri(u) if crate::app::opens(u) => u.clone(),
        Target::Uri(u) => format!("Not opened (Shiori opens web and mail links): {u}"),
    }
}

fn find_bar(d: &Doc, f: &Find) -> Element<Msg> {
    let w = d.window;
    let count = f.count();
    let status = if f.query.is_empty() {
        String::new()
    } else if count == 0 {
        if f.stopped {
            "Search stopped".into()
        } else if f.done() {
            "Not found".into()
        } else {
            "Searching…".into()
        }
    } else {
        let more = if f.done() { "" } else { "+" };
        let found = match f.ordinal() {
            Some(i) => format!("{i} of {count}{more}"),
            None => format!("{count}{more} found"),
        };
        if f.stopped { format!("{found} (search stopped)") } else { found }
    };
    let field = search_field(&f.query)
        .placeholder("Find in document")
        .on_change(move |q| Msg::FindQuery(w, q))
        .on_submit(Msg::FindNext)
        .id("find")
        .width(260.0);
    container(
        row![
            field,
            icon_button(Icon::ChevronUp)
                .toolbar()
                .enabled(count > 0)
                .on_press(Msg::FindPrevious)
                .tooltip("Previous  ⇧❖G"),
            icon_button(Icon::ChevronDown).toolbar().enabled(count > 0).on_press(Msg::FindNext).tooltip("Next  ❖G"),
            checkbox("Match Case", f.case).on_toggle(move |on| Msg::FindCase(w, on)),
            spacer(),
            text(status).role(if (count == 0 && f.done() && !f.query.is_empty()) || f.stopped {
                Role::Danger
            } else {
                Role::Text2
            }),
            button("Done").compact().on_press(Msg::FindClose(w)),
        ]
        .spacing(8.0),
    )
    .padding([4.0, 8.0])
    .fill(Tone::Chrome)
    .edges(Edge::BevelLo, Sides::BOTTOM)
    .width(Fill)
    .into()
}

// The sidebar.

fn sidebar(app: &Shiori, d: &Doc) -> Element<Msg> {
    let w = d.window;
    let has_outline = d.info().is_some_and(|i| !i.outline.is_empty());
    let tab = if has_outline { d.sidebar_tab } else { 0 };
    let content = if tab == 1 { contents(d) } else { thumbnails(app, d) };
    if !has_outline {
        return content;
    }
    column![
        container(segmented(["Pages", "Contents"], tab).on_select(move |t| Msg::SidebarTab(w, t)))
            .padding([6.0, 8.0])
            .center()
            .width(Fill),
        content,
    ]
    .into()
}

/// Each page small, the one being read selected; previews are asked for
/// as rows show.
fn thumbnails(app: &Shiori, d: &Doc) -> Element<Msg> {
    let w = d.window;
    let pw = (crate::app::PREVIEW * d.scale).round() as u32;
    let appearance = app.appearance(d);
    let images: Rc<HashMap<usize, Image>> = Rc::new(
        (0..d.pages())
            .filter_map(|i| d.display_tile(&d.layout.preview(i, pw), appearance).map(|img| (i, img)))
            .collect(),
    );
    let rows = d.thumbs.clone();
    let tx = app.stream.clone();
    let layout = d.layout.clone();
    let scale = d.scale;
    let n = d.pages();
    virtual_list(n, 176.0, move |i| -> Element<Msg> {
        // This row and those either side: kept, and drawn if they aren't.
        let ahead = i.saturating_sub(crate::app::THUMBS_AHEAD)..(i + crate::app::THUMBS_AHEAD + 1).min(n);
        let mut asked = false;
        {
            let mut t = rows.borrow_mut();
            for j in ahead.clone().filter(|j| *j != i).chain([i]) {
                t.saw(j as u32);
                if !images.contains_key(&j) && t.asked.insert(j as u32) {
                    asked = true;
                }
            }
        }
        if asked && let Some(tx) = &tx {
            tx.send(Msg::Thumb(w, i as u32));
        }
        let picture: Element<Msg> = match images.get(&i) {
            Some(img) => image(img.with_scale(1.0 / scale)).fit(Fit::Contain).width(Fill).height(Fill).into(),
            None => {
                let (pw, ph) = layout.pages[i];
                let h = 140.0_f64.min(112.0 * ph / pw.max(1.0));
                container(space(0.0)).fill(Tone::Raised).border(Edge::Line).width(h * pw / ph.max(1.0)).height(h).into()
            }
        };
        column![
            container(picture).center().width(Fill).height(148.0),
            text(format!("{}", i + 1)).role(Role::Text2).mono().tabular().center().width(Fill),
        ]
        .spacing(4.0)
        .padding([6.0, 8.0])
        .into()
    })
    .selected([d.current_page()])
    .reveal(d.current_page())
    .on_select(move |rows| rows.first().map_or(Msg::Nothing, |r| Msg::GoPage(w, *r)))
    .key("thumbnails")
    .into()
}

fn contents(d: &Doc) -> Element<Msg> {
    let w = d.window;
    let Some(info) = d.info() else { return space(0.0) };
    let mut targets = HashMap::new();
    let items = outline_items(&info.outline, &mut 1, &mut targets);
    // Where the view is, as it moves.
    let here = d.current_entry();
    let mut t = tree(Arc::new(items)).selected(here);
    if let Some(id) = here {
        t = t.reveal(id);
    }
    t.expanded(Arc::new(d.expanded.clone()))
        .on_toggle(move |id, open| Msg::OutlineToggle(w, id, open))
        .on_activate(move |id| Msg::Outline(w, id))
        .on_select(move |ids| ids.first().map_or(Msg::Nothing, |id| Msg::Outline(w, *id)))
        .key("contents")
        .into()
}

/// The path of a `file://` URL.
pub fn file_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(b) = u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?, 16)
        {
            out.push(b);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    use std::os::unix::ffi::OsStringExt;
    Some(PathBuf::from(std::ffi::OsString::from_vec(out)))
}

// Sheets.

pub fn sheet(app: &Shiori, s: WindowKey, sheet: &Sheet) -> Element<Msg> {
    match sheet {
        Sheet::Password { parent, text: pw } => {
            let d = app.doc(*parent);
            let name = d.map(Doc::name).unwrap_or_default();
            let tried = d.is_some_and(|d| matches!(d.load, Load::Locked { tried: true }));
            column![
                text(format!("“{name}” is protected by a password")).semibold(),
                text("Enter its password to open it.").role(Role::Text2),
                text_field(pw)
                    .password()
                    .placeholder("Password")
                    .on_change(move |t| Msg::SheetText(s, t))
                    .on_submit(Msg::SheetOk(s))
                    .error(tried.then(|| "That isn't its password.".to_owned()))
                    .id("password")
                    .width(Fill),
                row![
                    spacer(),
                    button("Cancel").cancel().on_press(Msg::SheetCancel(s)),
                    button("Open").default().on_press(Msg::SheetOk(s))
                ]
                .spacing(8.0),
            ]
            .spacing(10.0)
            .padding(20.0)
            .width(380.0)
            .into()
        }
        Sheet::GoTo { parent, text: t, error } => {
            let n = app.doc(*parent).map_or(0, Doc::pages);
            column![
                text("Go to Page").semibold(),
                text_field(t)
                    .placeholder(format!("1–{n}"))
                    .on_change(move |t| Msg::SheetText(s, t))
                    .on_submit(Msg::SheetOk(s))
                    .error(error.then(|| format!("Pages go from 1 to {n}.")))
                    .id("goto")
                    .width(Fill),
                row![
                    spacer(),
                    button("Cancel").cancel().on_press(Msg::SheetCancel(s)),
                    button("Go").default().on_press(Msg::SheetOk(s))
                ]
                .spacing(8.0),
            ]
            .spacing(10.0)
            .padding(20.0)
            .width(300.0)
            .into()
        }
        Sheet::Info { parent } => {
            let Some(d) = app.doc(*parent) else { return space(0.0) };
            let Some(info) = d.info() else { return space(0.0) };
            let mut rows: Vec<(String, String)> = Vec::new();
            for key in ["Title", "Author", "Subject", "Keywords"] {
                if let Some(v) = info.meta(key) {
                    rows.push((key.to_owned(), v.to_owned()));
                }
            }
            rows.push(("Pages".into(), info.pages.len().to_string()));
            if let Some((w, h)) = info.pages.first() {
                rows.push(("Page size".into(), page_size(*w, *h)));
            }
            if let Ok(m) = std::fs::metadata(&d.path) {
                rows.push(("Size".into(), file_size(m.len())));
            }
            if !info.version.is_empty() {
                rows.push(("PDF version".into(), info.version.clone()));
            }
            for (key, label) in [
                ("Creator", "Made with"),
                ("Producer", "Written by"),
                ("CreationDate", "Created"),
                ("ModificationDate", "Modified"),
            ] {
                if let Some(v) = info.meta(key) {
                    rows.push((label.into(), v.to_owned()));
                }
            }
            if info.encrypted {
                rows.push((
                    "Security".into(),
                    if info.can_copy { "Encrypted".into() } else { "Encrypted; copying not allowed".into() },
                ));
            }
            if info.forms {
                rows.push(("Forms".into(), "Has fields".into()));
            }
            rows.push(("Where".into(), d.path.parent().map(|p| p.display().to_string()).unwrap_or_default()));
            let grid: Vec<Element<Msg>> = rows
                .into_iter()
                .map(|(k, v)| {
                    row![text(k).role(Role::Text2).width(96.0), text(v).wrap().selectable().width(Fill)]
                        .spacing(12.0)
                        .align(Align::Start)
                        .into()
                })
                .collect();
            column![
                text(d.name()).semibold(),
                aizome_kit::widgets::layout::column(grid).spacing(6.0),
                row![spacer(), button("OK").default().on_press(Msg::SheetOk(s))],
            ]
            .spacing(12.0)
            .padding(20.0)
            .width(440.0)
            .into()
        }
    }
}

/// `8.5 × 11 in (Letter)`, `210 × 297 mm (A4)`, else the points.
pub fn page_size(w: f32, h: f32) -> String {
    let named = [
        ("Letter", 612.0, 792.0),
        ("Legal", 612.0, 1008.0),
        ("A4", 595.0, 842.0),
        ("A3", 842.0, 1191.0),
        ("A5", 420.0, 595.0),
    ];
    let close = |a: f32, b: f32| (a - b).abs() <= 2.0;
    for (name, nw, nh) in named {
        if (close(w, nw) && close(h, nh)) || (close(w, nh) && close(h, nw)) {
            return if name.starts_with('A') {
                format!("{:.0} × {:.0} mm ({name})", w / 72.0 * 25.4, h / 72.0 * 25.4)
            } else {
                format!("{} × {} in ({name})", trim(w / 72.0), trim(h / 72.0))
            };
        }
    }
    format!("{:.0} × {:.0} pt", w, h)
}

fn trim(v: f32) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

pub fn file_size(n: u64) -> String {
    const K: f64 = 1000.0;
    let f = n as f64;
    if f < K {
        format!("{n} bytes")
    } else if f < K * K {
        format!("{:.0} KB", f / K)
    } else if f < K * K * K {
        format!("{:.1} MB", f / K / K)
    } else {
        format!("{:.2} GB", f / K / K / K)
    }
}

// Menus.

pub fn menus(app: &Shiori) -> MenuBar<Msg> {
    let d = app.focused_doc();
    let open = d.is_some_and(|d| d.info().is_some());
    let any = d.is_some();
    let selected = d.is_some_and(|d| d.selection.is_some_and(|s| !s.is_empty()));
    let can_copy = selected && d.and_then(Doc::info).is_some_and(|i| i.can_copy);
    let finding = d.is_some_and(|d| d.find.as_ref().is_some_and(|f| f.count() > 0));
    let zoom = d.map(|d| d.zoom);
    let n = d.map_or(0, Doc::pages);
    let page = d.map_or(0, Doc::current_page);
    let file = Menu::new("File")
        .item(MenuItem::new("Open…", Msg::OpenPanel).shortcut(Shortcut::cmd('O')))
        .item(MenuItem::new("Reload", Msg::Reload).shortcut(Shortcut::cmd('R')).enabled(any))
        .separator()
        .item(MenuItem::new("Show in Hako", Msg::ShowInHako).shortcut(Shortcut::cmd('R').alt()).enabled(any))
        .item(MenuItem::new("Get Info", Msg::Info).shortcut(Shortcut::cmd('I')).enabled(open))
        .separator()
        .item(MenuItem::role_item("Close Window", MenuRole::CloseWindow).shortcut(Shortcut::cmd('W')));
    let edit = Menu::new("Edit")
        .item(MenuItem::new("Copy", Msg::Copy).role(MenuRole::Copy).shortcut(Shortcut::cmd('C')).enabled(can_copy))
        .item(
            MenuItem::new("Select All", Msg::SelectAll)
                .role(MenuRole::SelectAll)
                .shortcut(Shortcut::cmd('A'))
                .enabled(open),
        )
        .separator()
        .submenu(
            Menu::new("Find")
                .item(MenuItem::new("Find…", Msg::Find).role(MenuRole::Find).shortcut(Shortcut::cmd('F')).enabled(open))
                .item(
                    MenuItem::new("Find Next", Msg::FindNext)
                        .role(MenuRole::FindNext)
                        .shortcut(Shortcut::cmd('G'))
                        .enabled(finding),
                )
                .item(
                    MenuItem::new("Find Previous", Msg::FindPrevious)
                        .role(MenuRole::FindPrevious)
                        .shortcut(Shortcut::cmd('G').shift())
                        .enabled(finding),
                ),
        );
    let is = |z: Zoom| zoom == Some(z);
    let appearance = d.map_or(app.prefs.appearance, |doc| app.appearance(doc));
    let page_appearance = Menu::new("Page Appearance")
        .item(
            MenuItem::new("Original", Msg::SetPageMode(PageMode::Original))
                .checked(appearance.mode == PageMode::Original),
        )
        .item(MenuItem::new("Dark", Msg::SetPageMode(PageMode::Dark)).checked(appearance.mode == PageMode::Dark))
        .separator()
        .item(MenuItem::new("Toggle Dark Pages", Msg::ToggleDarkPage).shortcut(Shortcut::cmd('D').shift()));
    let protan_assist = protan_assist_menu(appearance.protan);
    let view = Menu::new("View")
        .item(
            MenuItem::new("Show Sidebar", Msg::ToggleSidebar)
                .shortcut(Shortcut::cmd('S').alt())
                .enabled(open)
                .checked(d.is_some_and(|d| d.sidebar)),
        )
        .separator()
        .submenu(page_appearance)
        .submenu(protan_assist)
        .separator()
        .item(MenuItem::new("Zoom In", Msg::ZoomIn).shortcut(Shortcut::cmd('+')).enabled(open))
        .item(MenuItem::new("Zoom Out", Msg::ZoomOut).shortcut(Shortcut::cmd('-')).enabled(open))
        .item(
            MenuItem::new("Actual Size", Msg::ActualSize)
                .shortcut(Shortcut::cmd('0'))
                .enabled(open)
                .checked(is(Zoom::Fixed(1.0))),
        )
        .item(
            MenuItem::new("Fit Width", Msg::FitWidth)
                .shortcut(Shortcut::cmd('8'))
                .enabled(open)
                .checked(is(Zoom::FitWidth)),
        )
        .item(
            MenuItem::new("Fit Page", Msg::FitPage)
                .shortcut(Shortcut::cmd('9'))
                .enabled(open)
                .checked(is(Zoom::FitPage)),
        )
        .separator()
        .item(
            MenuItem::new(
                if d.is_some_and(|d| d.fullscreen) { "Exit Full Screen" } else { "Enter Full Screen" },
                Msg::FullScreen,
            )
            .shortcut(Shortcut::cmd('F').ctrl())
            .enabled(any),
        );
    let go = Menu::new("Go")
        .item(
            MenuItem::new("Previous Page", Msg::PreviousPage)
                .shortcut(Shortcut::cmd_key(ShortcutKey::Up).alt())
                .enabled(open && page > 0),
        )
        .item(
            MenuItem::new("Next Page", Msg::NextPage)
                .shortcut(Shortcut::cmd_key(ShortcutKey::Down).alt())
                .enabled(open && page + 1 < n),
        )
        .separator()
        .item(MenuItem::new("First Page", Msg::FirstPage).shortcut(Shortcut::cmd_key(ShortcutKey::Up)).enabled(open))
        .item(MenuItem::new("Last Page", Msg::LastPage).shortcut(Shortcut::cmd_key(ShortcutKey::Down)).enabled(open))
        .separator()
        .item(MenuItem::new("Go to Page…", Msg::GoToPanel).shortcut(Shortcut::cmd('G').alt()).enabled(open));
    MenuBar::standard(&aizome_kit::AppInfo::new(crate::app::APP_ID, "Shiori", "Documents"))
        .replace("Edit", edit)
        .with_file_menu(file)
        .with_menu(view)
        .with_menu(go)
}
