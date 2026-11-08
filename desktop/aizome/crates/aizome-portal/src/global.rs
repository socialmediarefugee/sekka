//! `org.freedesktop.impl.portal.GlobalShortcuts`: an app asks, the person
//! says yes, the compositor binds. What keys it got are the compositor's
//! to know (it has the table and refuses a chord it already has), so the
//! keyboard reference lists exactly what was accepted, for as long as the
//! session lasts. Asked again each time: nothing is remembered.

use std::collections::HashMap;
use std::os::fd::AsRawFd;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use aizome_ipc::{Client, Event, GlobalShortcut, Request, Response};
use serde::{Deserialize, Serialize};
use zbus::object_server::{ObjectServer, SignalEmitter};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use crate::request::Options;
use crate::service::{CANCELLED, ENDED, Launcher, RequestHandle, SUCCESS};
use crate::worker::{self, Cancel, Outcome};

/// As many shortcuts as one session may ask for.
pub const MAX_SHORTCUTS: usize = 64;
/// As long as a description gets, in characters.
const MAX_TEXT: usize = 200;

/// What the person is asked about.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ask {
    pub app_id: String,
    pub shortcuts: Vec<GlobalShortcut>,
}

/// A string option; none if it's missing or isn't a string.
fn text(options: &Options, key: &str) -> Option<String> {
    options.get(key).and_then(|v| v.try_clone().ok()).and_then(|v| String::try_from(v).ok())
}

/// An app's text as it may be shown: no control characters, and bounded.
fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(MAX_TEXT).collect()
}

/// What can be offered of what an app sent: at most [`MAX_SHORTCUTS`], one
/// of each id, each with a key it would like. There's no asking which key
/// here, so one with no preference isn't bound.
pub fn from_bus(shortcuts: &[(String, Options)]) -> Vec<GlobalShortcut> {
    let mut out: Vec<GlobalShortcut> = Vec::new();
    for (id, options) in shortcuts.iter().take(MAX_SHORTCUTS) {
        let Some(trigger) = text(options, "preferred_trigger").filter(|t| !t.trim().is_empty()) else { continue };
        if out.iter().any(|s| s.id == *id) {
            continue;
        }
        let description = text(options, "description").map(|d| clean(&d)).unwrap_or_default();
        out.push(GlobalShortcut { id: clean(id), description, trigger: clean(&trigger) });
    }
    out
}

/// A trigger (`LOGO+SHIFT+a`) as the shortcut is shown: Aizome's glyphs and
/// order.
pub fn trigger_label(trigger: &str) -> String {
    let parts: Vec<&str> = trigger.split('+').map(str::trim).collect();
    let Some((key, mods)) = parts.split_last() else { return String::new() };
    let has = |names: &[&str]| mods.iter().any(|m| names.iter().any(|n| m.eq_ignore_ascii_case(n)));
    let mut s = String::new();
    for (names, glyph) in [
        (&["CTRL", "CONTROL"][..], "⌃"),
        (&["ALT", "OPTION"][..], "⌥"),
        (&["SHIFT"][..], "⇧"),
        (&["LOGO", "SUPER", "META"][..], "❖"),
    ] {
        if has(names) {
            s.push_str(glyph);
        }
    }
    let mut chars = key.chars();
    if let Some(first) = chars.next() {
        s.extend(first.to_uppercase());
        s.push_str(chars.as_str());
    }
    s
}

/// A string as a bus value.
fn owned(s: String) -> OwnedValue {
    OwnedValue::try_from(Value::new(s)).expect("a string has no file descriptors")
}

/// The shortcuts as the portal's results give them.
fn to_bus(shortcuts: &[GlobalShortcut]) -> Vec<(String, Options)> {
    shortcuts
        .iter()
        .map(|s| {
            let mut o = Options::new();
            o.insert("description".to_owned(), owned(s.description.clone()));
            o.insert("trigger_description".to_owned(), owned(trigger_label(&s.trigger)));
            (s.id.clone(), o)
        })
        .collect()
}

/// The `results` of `BindShortcuts` and `ListShortcuts`.
fn results(shortcuts: &[GlobalShortcut]) -> Options {
    let list = to_bus(shortcuts);
    let mut o = Options::new();
    o.insert("shortcuts".to_owned(), OwnedValue::try_from(Value::new(list)).expect("no file descriptors"));
    o
}

/// A session's accepted shortcuts, by its handle.
#[derive(Clone, Debug, Default)]
struct Session {
    app_id: String,
    shortcuts: Vec<GlobalShortcut>,
}

/// Every open session, by its handle: the bus's threads and the
/// compositor's link share them.
type Sessions = Arc<Mutex<HashMap<String, Session>>>;

/// A change for the compositor, and where its answer goes.
struct ToCompositor {
    session: String,
    app_id: String,
    shortcuts: Vec<GlobalShortcut>,
    answer: Option<async_channel::Sender<Vec<GlobalShortcut>>>,
}

/// What the compositor said: a shortcut's key went down or up.
struct Fired {
    session: String,
    id: String,
    pressed: bool,
}

/// Talking to the compositor, on a thread of its own. Registrations last
/// as long as this connection, so a portal that dies leaves no keys taken;
/// when the connection comes back (the compositor restarted) they're sent
/// again.
fn compositor_link(rx: Receiver<ToCompositor>, fired: Sender<Fired>, sessions: Sessions) {
    loop {
        let events = Client::connect().and_then(Client::events);
        let Ok(mut events) = events else {
            std::thread::sleep(Duration::from_secs(1));
            if let Ok(c) = rx.try_recv() {
                answer_none(c);
            }
            continue;
        };
        let current: Vec<(String, Session)> =
            sessions.lock().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        for (session, s) in current {
            let _ = events.request(&Request::SetGlobalShortcuts { session, app_id: s.app_id, shortcuts: s.shortcuts });
        }
        if !serve_link(&mut events, &rx, &fired) {
            return;
        }
    }
}

/// With no compositor to ask, nothing was accepted: whoever waits hears so.
fn answer_none(c: ToCompositor) {
    if let Some(a) = c.answer {
        let _ = a.send_blocking(Vec::new());
    }
}

/// Until the connection ends: true to connect again, false when the
/// service has gone.
fn serve_link(events: &mut aizome_ipc::Events, rx: &Receiver<ToCompositor>, fired: &Sender<Fired>) -> bool {
    loop {
        loop {
            match rx.try_recv() {
                Ok(c) => {
                    let request = Request::SetGlobalShortcuts {
                        session: c.session.clone(),
                        app_id: c.app_id.clone(),
                        shortcuts: c.shortcuts.clone(),
                    };
                    let accepted = match events.request(&request) {
                        Ok(Response::GlobalShortcuts { accepted }) => accepted,
                        Ok(other) => {
                            log::warn!("the compositor refused global shortcuts: {other:?}");
                            Vec::new()
                        }
                        Err(e) => {
                            log::warn!("the compositor: {e}");
                            answer_none(c);
                            return true;
                        }
                    };
                    if let Some(a) = c.answer {
                        let _ = a.send_blocking(accepted);
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => return false,
            }
        }
        // The thread both sends requests and waits for events, so it waits
        // with a short poll rather than in a read. A whole event may wait
        // in the reader's buffer, which poll can't see.
        if !events.buffered() {
            let mut fd = libc::pollfd { fd: events.stream().as_raw_fd(), events: libc::POLLIN, revents: 0 };
            let ready = unsafe { libc::poll(&mut fd, 1, 50) };
            if ready <= 0 {
                continue;
            }
        }
        match events.next() {
            Some(Ok(Event::GlobalShortcut { session, id, pressed })) => {
                if fired.send(Fired { session, id, pressed }).is_err() {
                    return false;
                }
            }
            Some(Ok(_)) => {}
            Some(Err(e)) if e.kind() == std::io::ErrorKind::InvalidData => log::debug!("an event: {e}"),
            _ => return true,
        }
    }
}

/// The interface, at the portal's object.
pub struct GlobalShortcuts {
    launch: Launcher,
    sessions: Sessions,
    to_compositor: Mutex<Sender<ToCompositor>>,
}

/// This program again, as the question.
pub fn own_consent() -> Launcher {
    Arc::new(|| {
        let exe = std::env::current_exe().unwrap_or_else(|_| "aizome-portal".into());
        let mut c = std::process::Command::new(exe);
        c.arg("--global-shortcuts");
        c
    })
}

impl GlobalShortcuts {
    /// Starts the compositor's side; `Fired` shortcuts come out of the
    /// returned receiver.
    pub fn new(launch: Launcher) -> (GlobalShortcuts, FiredReceiver) {
        let (tx, rx) = std::sync::mpsc::channel();
        let (fired_tx, fired_rx) = std::sync::mpsc::channel();
        let sessions: Sessions = Arc::default();
        let link = sessions.clone();
        std::thread::spawn(move || compositor_link(rx, fired_tx, link));
        (GlobalShortcuts { launch, sessions, to_compositor: Mutex::new(tx) }, FiredReceiver(fired_rx))
    }

    /// Sends a change to the compositor's thread.
    fn tell(&self, c: ToCompositor) {
        if let Err(e) = self.to_compositor.lock().unwrap().send(c) {
            log::warn!("the compositor's link has gone: {e}");
        }
    }

    /// Puts the question to the person, in a process of its own (a dialog that
    /// fails takes nothing with it), until it's answered or the frontend closes
    /// the request. The person's answer, or the response code to end with.
    async fn asked(&self, server: &ObjectServer, handle: &OwnedObjectPath, ask: Ask) -> Result<bool, u32> {
        let cancel = Cancel::default();
        if let Err(e) = server.at(handle, RequestHandle { cancel: cancel.clone() }).await {
            log::warn!("the request couldn't be served at {}: {e}", handle.as_str());
        }
        let (tx, rx) = async_channel::bounded(1);
        let launch = self.launch.clone();
        std::thread::spawn(move || {
            let input = serde_json::to_vec(&ask).unwrap_or_default();
            let _ = tx.send_blocking(worker::run(&mut launch(), &input, &cancel));
        });
        let outcome = rx.recv().await.unwrap_or(Outcome::Failed("the question's thread stopped".into()));
        let _ = server.remove::<RequestHandle, _>(handle).await;
        match outcome {
            Outcome::Answered(bytes) => Ok(serde_json::from_slice::<bool>(&bytes).unwrap_or(false)),
            Outcome::Closed => Err(ENDED),
            Outcome::Failed(why) => {
                log::warn!("{why}");
                Err(ENDED)
            }
        }
    }
}

/// Fired shortcuts, for the thread that says so on the bus.
pub struct FiredReceiver(Receiver<Fired>);

impl FiredReceiver {
    /// Say each as `Activated` or `Deactivated`, until the link ends.
    pub fn emit_on(self, connection: zbus::blocking::Connection) {
        for f in self.0 {
            let Ok(session) = OwnedObjectPath::try_from(f.session) else { continue };
            let time =
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
            let signal = if f.pressed { "Activated" } else { "Deactivated" };
            if let Err(e) = connection.emit_signal(
                None::<&str>,
                crate::OBJECT_PATH,
                "org.freedesktop.impl.portal.GlobalShortcuts",
                signal,
                &(session, f.id, time, Options::new()),
            ) {
                log::warn!("telling the app about its shortcut: {e}");
            }
        }
    }
}

#[zbus::interface(name = "org.freedesktop.impl.portal.GlobalShortcuts")]
impl GlobalShortcuts {
    /// A session is the app's until it's closed: nothing is bound yet.
    async fn create_session(
        &self,
        _handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        app_id: String,
        _options: Options,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> (u32, Options) {
        let path = session_handle.to_string();
        let session = SessionHandle {
            path: path.clone(),
            sessions: self.sessions.clone(),
            to_compositor: self.to_compositor.lock().unwrap().clone(),
        };
        if let Err(e) = server.at(&session_handle, session).await {
            log::warn!("the session couldn't be served at {path}: {e}");
            return (ENDED, Options::new());
        }
        self.sessions.lock().unwrap().insert(path, Session { app_id, shortcuts: Vec::new() });
        (SUCCESS, Options::new())
    }

    /// Asks the person, then the compositor, and answers with what was
    /// really bound: the compositor may refuse some of what was allowed.
    #[allow(clippy::too_many_arguments)]
    async fn bind_shortcuts(
        &self,
        handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        shortcuts: Vec<(String, Options)>,
        _parent_window: String,
        _options: Options,
        #[zbus(object_server)] server: &ObjectServer,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> (u32, Options) {
        let path = session_handle.to_string();
        let Some(app_id) = self.sessions.lock().unwrap().get(&path).map(|s| s.app_id.clone()) else {
            return (ENDED, Options::new());
        };
        let wanted = from_bus(&shortcuts);
        if wanted.is_empty() {
            return (SUCCESS, results(&[]));
        }
        match self.asked(server, &handle, Ask { app_id: app_id.clone(), shortcuts: wanted.clone() }).await {
            Ok(true) => {}
            Ok(false) => return (CANCELLED, Options::new()),
            Err(code) => return (code, Options::new()),
        }
        let (tx, rx) = async_channel::bounded(1);
        self.tell(ToCompositor { session: path.clone(), app_id, shortcuts: wanted, answer: Some(tx) });
        let accepted = rx.recv().await.unwrap_or_default();
        if let Some(s) = self.sessions.lock().unwrap().get_mut(&path) {
            s.shortcuts = accepted.clone();
        }
        let _ = Self::shortcuts_changed(&emitter, session_handle, to_bus(&accepted)).await;
        (SUCCESS, results(&accepted))
    }

    /// What this session holds now, as accepted.
    async fn list_shortcuts(&self, _handle: OwnedObjectPath, session_handle: OwnedObjectPath) -> (u32, Options) {
        match self.sessions.lock().unwrap().get(session_handle.as_str()) {
            Some(s) => (SUCCESS, results(&s.shortcuts)),
            None => (ENDED, Options::new()),
        }
    }

    #[zbus(signal)]
    async fn shortcuts_changed(
        emitter: &SignalEmitter<'_>,
        session_handle: OwnedObjectPath,
        shortcuts: Vec<(String, Options)>,
    ) -> zbus::Result<()>;

    #[zbus(property)]
    fn version(&self) -> u32 {
        1
    }
}

/// A session, at its handle: closing it gives its keys back.
struct SessionHandle {
    path: String,
    sessions: Sessions,
    to_compositor: Sender<ToCompositor>,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Session")]
impl SessionHandle {
    /// The app is done, or gone (the frontend closes a session whose app has
    /// left the bus).
    async fn close(&self, #[zbus(object_server)] server: &ObjectServer) {
        let gone = self.sessions.lock().unwrap().remove(&self.path);
        if let Some(s) = gone {
            let _ = self.to_compositor.send(ToCompositor {
                session: self.path.clone(),
                app_id: s.app_id,
                shortcuts: Vec::new(),
                answer: None,
            });
        }
        if let Ok(path) = OwnedObjectPath::try_from(self.path.clone()) {
            let _ = server.remove::<SessionHandle, _>(&path).await;
        }
    }

    #[zbus(property)]
    fn version(&self) -> u32 {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(pairs: &[(&str, &str)]) -> Options {
        pairs.iter().map(|(k, v)| ((*k).to_owned(), owned((*v).to_owned()))).collect()
    }

    #[test]
    fn only_what_can_be_bound_is_offered() {
        let list = vec![
            ("mute".to_owned(), options(&[("description", "Mute"), ("preferred_trigger", "CTRL+ALT+m")])),
            ("mute".to_owned(), options(&[("preferred_trigger", "CTRL+ALT+n")])),
            ("nokey".to_owned(), options(&[("description", "No preference")])),
            ("blank".to_owned(), options(&[("preferred_trigger", "  ")])),
        ];
        let got = from_bus(&list);
        assert_eq!(got.len(), 1, "one of each id, each with a key: {got:?}");
        assert_eq!(got[0].trigger, "CTRL+ALT+m");
        assert_eq!(got[0].description, "Mute");
    }

    #[test]
    fn what_an_app_sends_is_bounded_and_cleaned() {
        let long = format!("a\n{}", "b".repeat(5000));
        let list: Vec<(String, Options)> = (0..500)
            .map(|i| (format!("s{i}"), options(&[("description", &long), ("preferred_trigger", "CTRL+ALT+x")])))
            .collect();
        let got = from_bus(&list);
        assert_eq!(got.len(), MAX_SHORTCUTS);
        assert_eq!(got[0].description.chars().count(), MAX_TEXT);
        assert!(!got[0].description.contains('\n'));
    }

    #[test]
    fn triggers_read_in_aizomes_order() {
        assert_eq!(trigger_label("LOGO+SHIFT+a"), "⇧❖A");
        assert_eq!(trigger_label("CTRL+ALT+Return"), "⌃⌥Return");
        assert_eq!(trigger_label("F9"), "F9");
        assert_eq!(trigger_label("LOGO+space"), "❖Space");
    }

    #[test]
    fn results_say_what_was_bound() {
        let s = GlobalShortcut { id: "m".into(), description: "Mute".into(), trigger: "CTRL+ALT+m".into() };
        let bus = to_bus(std::slice::from_ref(&s));
        assert_eq!(bus[0].0, "m");
        assert_eq!(text(&bus[0].1, "trigger_description").as_deref(), Some("⌃⌥M"));
        assert!(results(&[s]).contains_key("shortcuts"));
    }
}
