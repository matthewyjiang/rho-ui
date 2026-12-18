//! Real session menu and local filesystem, with the two external responses held by the test.

use super::*;
use crate::app::export::{Failure, Includes, Mount, Payload, Request};
use futures::channel::oneshot;
use gpui_kit::component::{Theme, ThemeMode};
use rho_ui_core::transcript_file::Format;
use std::fs;

const MENU: &str = "Export conversation…";
const SAVE: &str = "export-save";

// SHA-256 of the three-byte test document "abc".
fn payload() -> Payload {
    Payload {
        bytes: b"abc",
        digest: [
            0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea, 0x41, 0x41, 0x40, 0xde, 0x5d, 0xae,
            0x22, 0x23, 0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c, 0xb4, 0x10, 0xff, 0x61,
            0xf2, 0x00, 0x15, 0xad,
        ],
    }
}

type Pick = (&'static str, oneshot::Sender<Option<PathBuf>>);
type Reply = oneshot::Sender<Result<Payload, Failure>>;
#[derive(Default)]
struct Prompts {
    picker: RefCell<Option<Pick>>,
    download: RefCell<Option<(Request, Reply)>>,
}

impl Prompts {
    fn mount(ui: &mut Harness) -> Rc<Self> {
        let answers = Rc::new(Self::default());
        let picker = Rc::clone(&answers);
        let download = Rc::clone(&answers);
        ui.cx.update(|cx| {
            cx.set_global(Mount {
                app: ui.app.downgrade(),
                byte_limit: u64::try_from(payload().bytes.len()).expect("fixture length fits u64"),
                picker: Box::new(move |name| {
                    let (tx, rx) = oneshot::channel();
                    assert!(
                        picker.picker.replace(Some((name, tx))).is_none(),
                        "only one picker"
                    );
                    Box::pin(async move { rx.await.expect("picker reply") })
                }),
                download: Box::new(move |request| {
                    let (tx, rx) = oneshot::channel();
                    assert!(
                        download.download.replace(Some((request, tx))).is_none(),
                        "only one request"
                    );
                    Box::pin(async move { rx.await.expect("download reply") })
                }),
            });
        });
        answers
    }

    fn choose(&self, ui: &mut Harness, path: &Path) -> (Request, Reply) {
        ui.click(SAVE);
        let (name, send) = self.picker.take().expect("local picker");
        assert_eq!(Path::new(name).extension(), path.extension());
        send.send(Some(path.to_owned())).expect("picker open");
        ui.wait_until("request", |_, _, _| self.download.borrow().is_some());
        self.download.take().expect("requested")
    }
}

fn shoot(ui: &mut Harness, state: &str) {
    for (width, mode, bounds) in [
        ("wide", ThemeMode::Light, (1200., 800.)),
        ("narrow", ThemeMode::Dark, (720., 640.)),
    ] {
        scale_window(ui, 100, bounds);
        ui.act(|w, cx| Theme::change(mode, Some(w), cx));
        ui.settle();
        ui.shot(&format!("{width}-{state}"));
    }
}

/// A remote session exports to a local file, with no change to the selected
/// session. A competing writer wins and the next picker keeps the choices.
#[test]
fn remote_export_keeps_the_selection_on_collision() {
    let local = FakeDaemon::start(Script::default());
    let studio = FakeDaemon::start(Script::default());
    studio.save_session(
        "gap",
        Path::new("/sample/chart"),
        "Why does the activity chart skip midnight?",
    );
    studio.retitle("gap", "Fix the midnight gap");
    keep(&studio, &["gap"]);
    let DaemonTarget::Socket(socket) = studio.target() else {
        panic!("synthetic socket")
    };
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("Studio")];
    let mut ui = Harness::open_with(
        "export",
        local.target(),
        Some(local),
        Machines {
            settings,
            remote_sockets: vec![("Studio".to_owned(), socket)],
            ..Machines::default()
        },
    );
    let prompts = Prompts::mount(&mut ui);
    ui.click("session-Studio-gap");
    ui.wait_for_session("caught up", |session| !session.is_replaying());
    let dir = tempfile::tempdir().expect("local folder");
    shoot(&mut ui, "conversation");
    ui.click("session-menu");
    shoot(&mut ui, "menu");
    click_menu_item(&mut ui, MENU);
    shoot(&mut ui, "default");
    ui.click("Full transcript");
    shoot(&mut ui, "full");
    ui.click("Markdown");
    ui.click("Tool calls and diffs");
    shoot(&mut ui, "custom");
    for file in ["taken.md", "fresh.md"] {
        let path = dir.path().join(file);
        let (request, answer) = prompts.choose(&mut ui, &path);
        assert_eq!(
            request.session,
            SessionKey::new(MachineId::remote("Studio"), SessionId::from("gap"))
        );
        assert_eq!(request.workspace, "/sample/chart");
        assert_eq!(
            (request.format, request.include),
            (
                Format::Markdown,
                Includes {
                    images: true,
                    tools_and_diffs: false,
                    timestamps: true
                }
            )
        );
        ui.cx.update(|cx| {
            assert!(ui
                .app
                .read(cx)
                .active_session()
                .expect("open")
                .read(cx)
                .daemon()
                .is_same_connection(&request.daemon));
        });
        if file == "taken.md" {
            fs::write(&path, "original").expect("concurrent save");
        }
        assert!(answer.send(Ok(payload())).is_ok());
        if file == "taken.md" {
            ui.wait_until("retry", |w, _, _| {
                is_usable(w, SAVE) && is_visible(w, "export-error")
            });
            assert_eq!(fs::read(&path).expect("original"), b"original");
            shoot(&mut ui, "collision");
        } else {
            ui.wait_until("saved", |_, _, _| path.exists());
            ui.settle();
            ui.act(|w, _| assert!(!is_visible(w, SAVE)));
            assert_eq!(fs::read(&path).expect("file"), b"abc");
        }
    }
    assert_eq!(ui.session().id(), &SessionId::from("gap"));
}

/// Dismissing the picker or dialog, losing the connection and receiving
/// provider failures must never publish a file or redirect a request.
#[test]
fn cancel_and_restart_do_not_publish_an_export() {
    let mut ui = Harness::start(
        "export-local",
        Script {
            replay_turns: 20,
            ..Script::default()
        },
    );
    let prompts = Prompts::mount(&mut ui);
    ui.open_old_session();
    let dir = tempfile::tempdir().expect("folder");
    let path = dir.path().join("out.html");
    open_from_menu(&mut ui, MENU);
    ui.click(SAVE);
    let (name, cancel) = prompts.picker.take().expect("picker");
    assert_eq!(name, "Conversation.html");
    cancel.send(None).expect("cancel");
    ui.wait_until("ready", |w, _, _| is_usable(w, SAVE));
    assert!(prompts.download.borrow().is_none());
    ui.act(|w, _| assert!(!is_visible(w, "export-error")));
    for failure in [Failure::Unsupported, Failure::Interrupted] {
        let (request, answer) = prompts.choose(&mut ui, &path);
        assert_eq!(request.session, SessionKey::local("old"));
        assert_eq!(
            (request.format, request.include),
            (
                Format::Html,
                Includes {
                    images: true,
                    tools_and_diffs: false,
                    timestamps: false
                }
            )
        );
        assert!(answer.send(Err(failure)).is_ok());
        ui.wait_until("error", |w, _, _| {
            is_usable(w, SAVE) && is_visible(w, "export-error")
        });
    }
    let (_, answer) = prompts.choose(&mut ui, &path);
    ui.click("export-cancel");
    ui.settle();
    assert!(answer.send(Ok(payload())).is_err(), "download cancelled");
    select_full_by_keyboard(&mut ui);
    let (request, late) = prompts.choose(&mut ui, &path);
    assert_eq!(
        request.include,
        Includes {
            images: true,
            tools_and_diffs: true,
            timestamps: true
        }
    );
    let app = ui.app.clone();
    ui.act(|window, cx| {
        app.update(cx, |app, cx| {
            crate::app::export::detached(
                rho_ui_core::Detached::Restarting,
                app,
                &request.session,
                window,
                cx,
            );
        });
    });
    ui.settle();
    assert!(
        late.send(Ok(payload())).is_err(),
        "a terminal detach must cancel before the socket closes"
    );
    ui.fake().restart();
    ui.wait_for_daemon("reconnected", |fake| fake.attaches("old") >= 2);
    ui.settle();

    ui.act(|w, _| assert!(is_visible(w, SAVE) && !is_usable(w, SAVE)));
    ui.act(|w, cx| w.press("escape", cx));
    ui.settle();
    assert_eq!(fs::read_dir(dir.path()).expect("folder").count(), 0);
    assert_eq!(ui.session().id(), &SessionId::from("old"));
    ui.wait_until("new attachment", |_, cx, app| {
        app.active_session()
            .is_some_and(|v| v.read(cx).export_attachment().is_some())
    });
    open_from_menu(&mut ui, MENU);
    ui.click("JSON");
    ui.click("Images");
    let file = dir.path().join("saved.json");
    let (request, answer) = prompts.choose(&mut ui, &file);
    assert_eq!(
        (request.format, request.include),
        (
            Format::Json,
            Includes {
                images: false,
                tools_and_diffs: false,
                timestamps: false
            }
        )
    );
    assert!(answer.send(Ok(payload())).is_ok());
    ui.wait_until("saved on this computer", |_, _, _| file.exists());
    assert_eq!(fs::read(&file).expect("local file"), b"abc");
}

/// Starting from a draft consumes the attachment before the session view exists.
#[test]
fn export_new_conversation() {
    let mut ui = Harness::start("export-new", Script::default());
    let prompts = Prompts::mount(&mut ui);
    replied(&mut ui);
    open_from_menu(&mut ui, MENU);
    let dir = tempfile::tempdir().expect("folder");
    ui.click(SAVE);
    let (_, send) = prompts.picker.take().expect("picker");
    send.send(Some(dir.path().join("invalid.exe")))
        .expect("picked");
    ui.wait_until("choose another filename", |w, _, _| {
        is_usable(w, SAVE) && is_visible(w, "export-error")
    });
    ui.click("JSON");
    ui.wait_until("name guidance cleared", |w, _, _| {
        !is_visible(w, "export-error")
    });
    ui.click("HTML");
    assert!(
        prompts.download.borrow().is_none(),
        "no download for an invalid name"
    );
    let path = dir.path().join("new.html");
    let (request, answer) = prompts.choose(&mut ui, &path);
    assert_eq!(&request.session.id, ui.session().id());
    assert!(answer.send(Ok(payload())).is_ok());
    ui.wait_until("saved", |_, _, _| path.exists());
    assert_eq!(fs::read(path).expect("local file"), b"abc");
}

/// A recovering link must not revive an old picker, but a fresh export
/// still works on the same attachment.
#[cfg(unix)]
#[test]
fn export_after_a_stall() {
    let (_home, remote, sshd, mut ui) =
        reconnect::open_old_on_box("export-stall", Script::default());
    let prompts = Prompts::mount(&mut ui);
    let dir = tempfile::tempdir().expect("folder");
    let path = dir.path().join("answer.html");
    open_from_menu(&mut ui, MENU);
    ui.click(SAVE);
    let (_, picker) = prompts.picker.take().expect("picker pending");
    sshd.unreachable();
    sshd.stall();
    ui.wait_until("stalled", |w, _, _| is_visible(w, "link-notice"));
    sshd.resume();
    ui.wait_until("recovered", |w, _, _| !is_visible(w, "link-notice"));
    assert_eq!(remote.attaches("old"), 1);
    assert!(
        picker.send(Some(path.clone())).is_err(),
        "old picker cancelled"
    );
    ui.act(|w, cx| w.press("escape", cx));
    ui.settle();
    open_from_menu(&mut ui, MENU);
    let (_, answer) = prompts.choose(&mut ui, &path);
    assert!(answer.send(Ok(payload())).is_ok());
    ui.wait_until("saved", |_, _, _| path.exists());
    assert_eq!(fs::read(path).expect("local file"), b"abc");
}

/// Reopening shows the cached conversation before its old subscription ends.
#[test]
fn export_waits_for_a_new_attachment() {
    let mut ui = Harness::start(
        "export-held",
        Script {
            replay_turns: 20,
            ..Script::default()
        },
    );
    let _prompts = Prompts::mount(&mut ui);
    ui.open_old_session();
    ui.click("session-local-s1");
    ui.wait_for_daemon("let go", |fake| fake.followers("old") == 0);
    let release = ui.cx.update(|cx| {
        ui.app.update(cx, |app, cx| {
            crate::app::export::hold_detach(app, &SessionKey::local("old"), cx)
        })
    });
    ui.click("session-local-old");
    ui.click("session-menu");
    ui.settle();
    ui.act(|w, cx| {
        let labels = menu_labels(w);
        assert!(
            !labels.is_empty() && !labels.iter().any(|item| item == MENU),
            "not following yet: {labels:?}"
        );
        w.press("escape", cx);
    });
    release.send(()).expect("detach pending");
    ui.wait_for_daemon("followed again", |fake| fake.attaches("old") == 2);
    ui.wait_for_session("caught up", |session| !session.is_replaying());
    open_from_menu(&mut ui, MENU);
    ui.wait_until("save available", |w, _, _| is_usable(w, SAVE));
    ui.click("export-cancel");
    ui.settle();
    let app = ui.app.clone();
    ui.act(|window, cx| {
        assert!(
            !crate::app::export::offer_during_delete(&app, window, cx),
            "deletion ends the attachment immediately"
        );
    });
}

fn select_full_by_keyboard(ui: &mut Harness) {
    ui.click("session-menu");
    ui.settle();
    ui.act(|w, cx| {
        let rows = menu_labels(w);
        assert_eq!(rows.last().expect("item"), MENU);
        for _ in rows {
            w.press("down", cx);
        }
        w.press("enter", cx);
    });
    ui.settle();
    ui.act(|w, cx| w.press("tab", cx));
    ui.settle();
    ui.act(|w, cx| w.press("right", cx));
    ui.settle();
}

/// A listed session can stop being observed without a connection change.
#[test]
fn unload_cancels_before_the_next_reply() {
    let mut ui = Harness::start(
        "export-unload",
        Script {
            replay_turns: 20,
            ..Script::default()
        },
    );
    let prompts = Prompts::mount(&mut ui);
    ui.open_old_session();
    open_from_menu(&mut ui, MENU);
    let dir = tempfile::tempdir().expect("folder");
    let (request, answer) = prompts.choose(&mut ui, &dir.path().join("file.html"));
    let app = ui.app.clone();
    ui.act(|window, cx| {
        app.update(cx, |app, cx| {
            crate::app::export::detached(
                rho_ui_core::Detached::Unloaded,
                app,
                &request.session,
                window,
                cx,
            );
        });
    });
    ui.settle();
    assert!(
        answer.send(Ok(payload())).is_err(),
        "unload cancels the held download"
    );
    ui.act(|w, _| assert!(is_visible(w, "export-error") && !is_usable(w, SAVE)));
    assert_eq!(fs::read_dir(dir.path()).expect("local folder").count(), 0);
}
