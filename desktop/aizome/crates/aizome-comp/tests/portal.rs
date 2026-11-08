//! Aizome's file chooser (`aizome-portal --file-chooser`, what the portal
//! backend runs for each request) under the real compositor, over an app
//! that exported its window as a portal request names it: the chooser is
//! that window's dialog, has the keys, and answers with what was chosen.
//!
//! Ignored unless `AIZOME_PORTAL_TEST_BIN` names the `aizome-portal` under
//! test (`cargo build -p aizome-portal`).

mod common;

use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::process::{Child, Stdio};

use common::desktop::*;
use common::*;

fn chooser(c: &Compositor, bin: &str, request: serde_json::Value) -> Child {
    let mut child = command(c, bin)
        .arg("--file-chooser")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(std::fs::File::create(c.dir.join("chooser.log")).unwrap())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(&serde_json::to_vec(&request).unwrap()).unwrap();
    child
}

fn answer(child: Child) -> serde_json::Value {
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "the chooser failed: {}", out.status);
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
#[ignore = "requires AIZOME_PORTAL_TEST_BIN pointing at the aizome-portal under test"]
fn the_chooser_is_the_exporting_windows_dialog() {
    let bin = std::env::var("AIZOME_PORTAL_TEST_BIN").expect("aizome-portal binary");
    let c = Compositor::start(Options { outputs: &["1280x800@1"], renderer: Some("pixman"), ..Default::default() });
    let documents = c.dir.join("home/Documents");
    std::fs::create_dir_all(&documents).unwrap();
    std::fs::write(documents.join("letter.txt"), "Dear Aizome").unwrap();

    let app = c.client(Spec::new("org.example.Editor", 0x26a269));
    let parent = c.wait_window("org.example.Editor");
    app.send(Cmd::Export);
    wait("the exported handle", || app.seen().exported.is_some());
    let handle = app.seen().exported.unwrap();

    let child = chooser(
        &c,
        &bin,
        serde_json::json!({
            "mode": "open",
            "app_id": "org.example.Editor",
            "parent_window": format!("wayland:{handle}"),
            "title": "Open Letter",
            "current_folder": documents.as_os_str().as_bytes(),
        }),
    );
    let dialog = c.wait_window("org.aizome.FileChooser");
    assert_eq!(dialog.parent, Some(parent.id), "the chooser isn't the editor's dialog: {dialog:?}");
    assert_eq!(dialog.title, "Open Letter");
    wait("the chooser focused", || c.window("org.aizome.FileChooser").is_some_and(|w| w.focused));
    // The list has the keys: the first file, then Return opens it.
    tap(&c, "down");
    tap(&c, "return");
    let a = answer(child);
    let uri = format!("file://{}", documents.join("letter.txt").display());
    assert_eq!(a["uris"], serde_json::json!([uri]), "{a}");
    wait("the chooser gone", || c.window("org.aizome.FileChooser").is_none());

    // Without a handle the compositor knows, it stands on its own; Escape
    // cancels.
    let child = chooser(&c, &bin, serde_json::json!({ "mode": "save", "parent_window": "wayland:no-such-handle" }));
    let dialog = c.wait_window("org.aizome.FileChooser");
    assert_eq!(dialog.parent, None);
    wait("the chooser focused", || c.window("org.aizome.FileChooser").is_some_and(|w| w.focused));
    tap(&c, "escape");
    assert_eq!(answer(child), serde_json::Value::Null);
}

/// The whole of a global shortcut: a private bus, the real portal and its
/// question, the real compositor. `gdbus` and `dbus-daemon` need to be on
/// the path (they are in `nix develop .#aizome`).
#[test]
#[ignore = "requires AIZOME_PORTAL_TEST_BIN pointing at the aizome-portal under test"]
fn a_global_shortcut_from_the_bus_to_the_key() {
    use std::io::{BufRead, BufReader};
    let bin = std::env::var("AIZOME_PORTAL_TEST_BIN").expect("aizome-portal binary");
    const NAME: &str = "org.freedesktop.impl.portal.desktop.aizome";
    const OBJECT: &str = "/org/freedesktop/portal/desktop";
    const GS: &str = "org.freedesktop.impl.portal.GlobalShortcuts";
    let c = Compositor::start(Options {
        outputs: &["1280x800@1"],
        renderer: Some("pixman"),
        settings: "[input.keyboard]\noptions = \"\"\n",
        ..Default::default()
    });
    let app = c.client(Spec::new("org.aizome.Test", 0x2222cc));
    c.wait_window("org.aizome.Test");
    app.wait_seen("keyboard focus", |s| s.keyboard_focus);

    let mut daemon = std::process::Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address=1", "--nosyslog"])
        .stdout(Stdio::piped())
        .spawn()
        .expect("dbus-daemon");
    let mut address = String::new();
    BufReader::new(daemon.stdout.take().unwrap()).read_line(&mut address).unwrap();
    let address = address.trim().to_owned();

    let gdbus = |args: &[&str]| {
        let out = std::process::Command::new("gdbus")
            .args(["call", "--address", &address, "--dest", NAME])
            .args(args)
            .output()
            .expect("gdbus");
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let mut portal = command(&c, &bin)
        .env("DBUS_SESSION_BUS_ADDRESS", &address)
        .env("AIZOME_SOCKET", &c.ipc)
        .stderr(std::fs::File::create(c.dir.join("portal.log")).unwrap())
        .spawn()
        .unwrap();
    wait("the portal's name", || {
        std::process::Command::new("gdbus")
            .args(["introspect", "--address", &address, "--dest", NAME, "--object-path", OBJECT])
            .output()
            .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains(GS))
    });
    let log = c.dir.join("monitor.log");
    let mut monitor = std::process::Command::new("gdbus")
        .args(["monitor", "--address", &address, "--dest", NAME])
        .stdout(std::fs::File::create(&log).unwrap())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300));

    const SESSION: &str = "/org/test/session/one";
    let r = gdbus(&[
        "--object-path",
        OBJECT,
        "--method",
        &format!("{GS}.CreateSession"),
        "/org/test/req/1",
        SESSION,
        "org.example.Chat",
        "@a{sv} {}",
    ]);
    assert!(r.contains("uint32 0"), "{r}");

    // Binding waits for the person; another thread answers for them.
    let answered = {
        let (address, gs) = (address.clone(), format!("{GS}.BindShortcuts"));
        std::thread::spawn(move || {
            let out = std::process::Command::new("gdbus")
                .args(["call", "--timeout", "60", "--address", &address, "--dest", NAME, "--object-path", OBJECT, "--method", &gs])
                .args([
                    "/org/test/req/2",
                    SESSION,
                    "[('mute', {'description': <'Mute'>, 'preferred_trigger': <'CTRL+ALT+m'>}), ('taken', {'preferred_trigger': <'LOGO+space'>})]",
                    "",
                    "@a{sv} {}",
                ])
                .output()
                .expect("gdbus");
            String::from_utf8_lossy(&out.stdout).into_owned()
        })
    };
    let dialog = c.wait_window("org.aizome.GlobalShortcuts");
    assert_eq!(dialog.title, "Global Shortcuts");
    wait("the question focused", || c.window("org.aizome.GlobalShortcuts").is_some_and(|w| w.focused));
    keep(&c.screenshot(), "global-shortcuts-question");
    tap(&c, "return");
    let r = answered.join().unwrap();
    assert!(r.contains("uint32 0") && r.contains("mute") && r.contains("⌃⌥M"), "{r}");
    assert!(!r.contains("taken"), "the system's chord wasn't given: {r}");
    wait("the question gone", || c.window("org.aizome.GlobalShortcuts").is_none());

    let r = gdbus(&["--object-path", OBJECT, "--method", &format!("{GS}.ListShortcuts"), "/org/test/req/3", SESSION]);
    assert!(r.contains("mute"), "{r}");

    wait("the app has the keys again", || app.seen().keyboard_focus);
    c.ok(aizome_ipc::Request::Synthesize { events: vec![aizome_ipc::Synthetic::Chord { keys: "ctrl+alt+m".into() }] });
    wait("Activated and Deactivated", || {
        let t = std::fs::read_to_string(&log).unwrap_or_default();
        t.contains(".Activated") && t.contains(".Deactivated") && t.contains("'mute'")
    });
    assert!(!app.seen().keys.iter().any(|(k, _)| *k == 50), "the app behind heard it");

    gdbus(&["--object-path", SESSION, "--method", "org.freedesktop.impl.portal.Session.Close"]);
    let bindings = || {
        let aizome_ipc::Response::KeyBindings { bindings } = c.request(aizome_ipc::Request::KeyBindings) else {
            panic!()
        };
        bindings.iter().any(|b| b.action.starts_with("global:"))
    };
    wait("the key given back", || !bindings());
    let _ = monitor.kill();
    let _ = portal.kill();
    let _ = daemon.kill();
    let _ = (monitor.wait(), portal.wait(), daemon.wait());
}
