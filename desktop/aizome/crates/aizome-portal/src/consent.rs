//! The question a global shortcut needs asked: may this app have these
//! keys everywhere? One window that answers `true` or `false` and quits.

use aizome_kit::prelude::*;

use crate::global::{Ask, trigger_label};

/// The window's app id.
pub const APP_ID: &str = "org.aizome.GlobalShortcuts";

#[derive(Clone, Debug)]
pub enum Msg {
    Answer(bool),
}

/// The window, and the answer once it's been given. Closing it without
/// answering is a no: `allowed` starts false.
pub struct Consent {
    pub ask: Ask,
    pub allowed: bool,
    window: Option<WindowKey>,
}

impl Consent {
    /// The question, not yet answered.
    pub fn new(ask: Ask) -> Consent {
        Consent { ask, allowed: false, window: None }
    }

    /// Who's asking, in words. An app id comes from the app's sandbox or
    /// from the app: it's shown as it is.
    fn who(&self) -> String {
        if self.ask.app_id.is_empty() { "An application".to_owned() } else { self.ask.app_id.clone() }
    }
}

impl Program for Consent {
    type Msg = Msg;

    fn info(&self) -> AppInfo {
        AppInfo::new(APP_ID, "Global Shortcuts", "Keyboard")
    }

    fn launched(&mut self, cx: &mut Cx<Msg>) {
        self.window = Some(cx.open_window(WindowSpec::new("Global Shortcuts").size(460.0, 320.0)));
    }

    fn update(&mut self, msg: Msg, cx: &mut Cx<Msg>) {
        let Msg::Answer(yes) = msg;
        self.allowed = yes;
        cx.quit();
    }

    fn close_requested(&mut self, _window: WindowKey, cx: &mut Cx<Msg>) -> bool {
        cx.quit();
        true
    }

    fn view(&self, _window: WindowKey) -> Element<Msg> {
        let mut rows: Vec<Element<Msg>> =
            vec![text(format!("{} would like keys that work in every app:", self.who())).into(), space(6.0)];
        for s in &self.ask.shortcuts {
            let what = if s.description.is_empty() { s.id.clone() } else { s.description.clone() };
            rows.push(text(format!("{}    {what}", trigger_label(&s.trigger))).into());
        }
        rows.push(space(6.0));
        rows.push(text("Keys Aizome already uses won't be given to it.").into());
        let buttons = row(vec![
            button("Don't Allow").cancel().on_press(Msg::Answer(false)).into(),
            button("Allow").default().on_press(Msg::Answer(true)).into(),
        ])
        .spacing(8.0);
        rows.push(buttons.into());
        column(rows).spacing(8.0).padding(20.0).into()
    }
}
