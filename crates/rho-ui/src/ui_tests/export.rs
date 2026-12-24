//! Actual socket and local files. Only the platform picker response is intercepted.

use super::*;
use futures::channel::oneshot;
use gpui_kit::component::{Theme, ThemeMode};
use rho_ui_core::fake_daemon::export::{
    ErrorCode, Exports, Reply, RpcError, SessionExportBeginParams, SessionWorkspaceDigest,
    TranscriptBytes, TranscriptFormat as Format, TranscriptPart, TranscriptReceipt,
};
use std::{fs, future::Future};

const MENU: &str = "Export conversation…";
const SAVE: &str = "export-save";

fn deliver(answer: &Reply, receipt: TranscriptReceipt) {
    for bytes in [b"a".as_slice(), b"bc"] {
        assert!(answer
            .try_send(Ok(TranscriptPart::Data(
                TranscriptBytes::new(bytes.to_vec()).expect("small")
            )))
            .is_ok());
    }
    assert!(answer
        .try_send(Ok(TranscriptPart::Complete(receipt)))
        .is_ok());
}

fn receipt() -> TranscriptReceipt {
    TranscriptReceipt {
        bytes: 3,
        sha256: [
            0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea, 0x41, 0x41, 0x40, 0xde, 0x5d, 0xae,
            0x22, 0x23, 0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c, 0xb4, 0x10, 0xff, 0x61,
            0xf2, 0x00, 0x15, 0xad,
        ],
    }
}

type Pick = (&'static str, oneshot::Sender<Option<PathBuf>>);
#[derive(Default, Clone)]
struct Prompts {
    picker: Rc<RefCell<Option<Pick>>>,
}
impl gpui_kit::Global for Prompts {}

pub(crate) fn intercept(
    name: &'static str,
    prompt: impl Future<Output = Option<Option<PathBuf>>> + 'static,
    cx: &App,
) -> impl Future<Output = Option<Option<PathBuf>>> + 'static {
    let wait = cx.try_global::<Prompts>().map(|prompts| {
        let (tx, rx) = oneshot::channel();
        assert!(
            prompts.picker.replace(Some((name, tx))).is_none(),
            "one picker"
        );
        rx
    });
    async move {
        match wait {
            Some(rx) => rx.await.ok(),
            None => prompt.await,
        }
    }
}

impl Prompts {
    fn mount(ui: &mut Harness) -> Self {
        let answers = Self::default();
        ui.cx.update(|cx| cx.set_global(answers.clone()));
        answers
    }

    fn pick(&self, ui: &mut Harness, path: &Path) {
        ui.click(SAVE);
        let (name, send) = self.picker.take().expect("local picker");
        assert_eq!(Path::new(name).extension(), path.extension());
        send.send(Some(path.to_owned())).expect("picker open");
    }

    fn choose(&self, ui: &mut Harness, path: &Path) -> (SessionExportBeginParams, Reply) {
        self.pick(ui, path);
        ui.wait_for_daemon("download", FakeDaemon::export_requested);
        ui.fake().take_export().expect("requested")
    }
}

fn script() -> Script {
    Script {
        exports: Exports::Held,
        ..Script::default()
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
    let studio = FakeDaemon::start(script());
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
        prompts.pick(&mut ui, &path);
        ui.wait_until("Studio download", |_, _, _| studio.export_requested());
        let (request, answer) = studio.take_export().expect("requested");
        assert_eq!(request.session.as_str(), "gap");
        assert_eq!(
            request.workspace_sha256,
            SessionWorkspaceDigest::of("/sample/chart")
        );
        assert_eq!(request.format, Format::Markdown);
        assert!(request.include_images && !request.include_tools && request.include_timestamps);
        assert!(ui.fake().take_export().is_none());
        if file == "taken.md" {
            fs::write(&path, "original").expect("concurrent save");
        }
        deliver(&answer, receipt());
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
            ..script()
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
    assert!(ui.fake().take_export().is_none());
    ui.act(|w, _| assert!(!is_visible(w, "export-error")));
    let (request, answer) = prompts.choose(&mut ui, &path);
    assert_eq!(request.session.as_str(), "old");
    assert_eq!(request.format, Format::Html);
    assert!(request.include_images && !request.include_tools && !request.include_timestamps);
    let denied = RpcError::new(ErrorCode::CapabilityRequired, "private diagnostic");
    assert!(answer.try_send(Err(denied)).is_ok());
    ui.wait_until("error", |w, _, _| {
        is_usable(w, SAVE) && is_visible(w, "export-error")
    });
    let (_, answer) = prompts.choose(&mut ui, &path);
    deliver(
        &answer,
        TranscriptReceipt {
            sha256: [0; 32],
            ..receipt()
        },
    );
    ui.wait_until("verification failure", |w, _, _| {
        is_usable(w, SAVE) && is_visible(w, "export-error")
    });
    assert!(!path.exists());
    let (_, answer) = prompts.choose(&mut ui, &path);
    ui.click("export-cancel");
    ui.wait_until("transfer closed", |_, _, _| answer.is_closed());
    select_full_by_keyboard(&mut ui);
    let (request, late) = prompts.choose(&mut ui, &path);
    assert!(request.include_images && request.include_tools && request.include_timestamps);
    let app = ui.app.clone();
    ui.act(|window, cx| {
        app.update(cx, |app, cx| {
            crate::app::export::detached(
                rho_ui_core::Detached::Restarting,
                app,
                &SessionKey::local("old"),
                window,
                cx,
            );
        });
    });
    ui.settle();
    ui.wait_until("transfer closed before EOF", |_, _, _| late.is_closed());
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
    assert_eq!(request.format, Format::Json);
    assert!(!request.include_images && !request.include_tools && !request.include_timestamps);
    deliver(&answer, receipt());
    ui.wait_until("saved on this computer", |_, _, _| file.exists());
    assert_eq!(fs::read(&file).expect("local file"), b"abc");
}

/// Starting from a draft consumes the attachment before the session view exists.
#[test]
fn export_new_conversation() {
    let mut ui = Harness::start("export-new", script());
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
        ui.fake().take_export().is_none(),
        "no download for an invalid name"
    );
    let path = dir.path().join("new.html");
    let (request, answer) = prompts.choose(&mut ui, &path);
    assert_eq!(request.session.as_str(), ui.session().id().as_str());
    deliver(&answer, receipt());
    ui.wait_until("saved", |_, _, _| path.exists());
    assert_eq!(fs::read(path).expect("local file"), b"abc");
}

/// A recovering link must not revive an old picker, but a fresh export
/// still works on the same attachment.
#[cfg(unix)]
#[test]
fn export_after_a_stall() {
    let (_home, remote, sshd, mut ui) = reconnect::open_old_on_box("export-stall", script());
    let prompts = Prompts::mount(&mut ui);
    let dir = tempfile::tempdir().expect("folder");
    let path = dir.path().join("answer.html");
    open_from_menu(&mut ui, MENU);
    ui.click(SAVE);
    let (_, picker) = prompts.picker.take().expect("picker pending");
    sshd.unreachable();
    sshd.stall();
    ui.wait_until("stalled", |_, cx, app| reconnect::is_down(app, cx));
    sshd.resume();
    ui.wait_until("recovered", |_, cx, app| !reconnect::is_down(app, cx));
    assert_eq!(remote.attaches("old"), 1);
    assert!(
        picker.send(Some(path.clone())).is_err(),
        "old picker cancelled"
    );
    ui.act(|w, cx| w.press("escape", cx));
    ui.settle();
    open_from_menu(&mut ui, MENU);
    prompts.pick(&mut ui, &path);
    ui.wait_until("remote download", |_, _, _| remote.export_requested());
    let (_, answer) = remote.take_export().expect("remote");
    deliver(&answer, receipt());
    ui.wait_until("saved", |_, _, _| path.exists());
    assert_eq!(fs::read(path).expect("local file"), b"abc");
    ui.settle();
    let app = ui.app.clone();
    let key = SessionKey::new(MachineId::remote("box"), SessionId::from("old"));
    for count in [1, 2] {
        sshd.stall();
        ui.wait_until("stalled", |_, cx, app| reconnect::is_down(app, cx));
        ui.act(|window, cx| {
            app.update(cx, |app, cx| {
                crate::app::export::detached(rho_ui_core::Detached::Behind, app, &key, window, cx);
            });
        });
        sshd.resume();
        if count == 2 {
            remote.release(Answers::Attaches);
        }
        ui.wait_until("back online", |_, cx, app| !reconnect::is_down(app, cx));
        ui.wait_for_session("held replay settles", |session| !session.is_replaying());
        no_export(&mut ui);
        assert_eq!(remote.attaches("old"), count, "no implicit reattach");
        ui.click("session-local-s1");
        ui.wait_until("old subscription released", |_, _, _| {
            remote.followers("old") == 0
        });
        if count == 1 {
            remote.hold(Answers::Attaches);
        }
        ui.click("session-box-old");
        if count == 1 {
            ui.wait_until("held reattach", |_, _, _| {
                remote.waiting(Answers::Attaches) == 1
            });
        }
    }
    ui.wait_until("fresh attachment", |_, _, _| remote.attaches("old") == 3);
    ui.wait_for_session("caught up", |session| !session.is_replaying());
    open_from_menu(&mut ui, MENU);
    ui.wait_until("save available", |w, _, _| is_usable(w, SAVE));
}

/// Reopening shows the cached conversation before its old subscription ends.
#[test]
fn export_waits_for_a_new_attachment() {
    let mut ui = Harness::start(
        "export-held",
        Script {
            replay_turns: 20,
            ..script()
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
    no_export(&mut ui);
    release.send(()).expect("detach pending");
    ui.wait_for_daemon("followed again", |fake| fake.attaches("old") == 2);
    ui.wait_for_session("caught up", |session| !session.is_replaying());
    open_from_menu(&mut ui, MENU);
    ui.wait_until("save available", |w, _, _| is_usable(w, SAVE));
    ui.click("export-cancel");
    ui.settle();
    let app = ui.app.clone();
    let (arrived, release) = ui.fake().hold_delete();
    let arrived = RefCell::new(arrived);
    let key = SessionKey::local("old");
    ui.act(|window, cx| {
        app.update(cx, |app, cx| {
            crate::app::export::delete(app, key.clone(), window, cx);
        });
    });
    ui.wait_until("delete pending", |_, _, _| {
        arrived.borrow_mut().try_recv().is_ok()
    });
    ui.act(|window, cx| {
        app.update(cx, |app, cx| {
            crate::app::export::follow_again(app, &key, window, cx);
        });
    });
    ui.wait_for_daemon("follow during deletion", |fake| fake.attaches("old") == 3);
    ui.wait_for_session("caught up", |session| !session.is_replaying());
    no_export(&mut ui);
    release.send(()).expect("delete held");
    ui.wait_for_daemon("reattach after refusal", |fake| fake.attaches("old") == 4);
    click_label(&mut ui, "Close");
    ui.settle();
    ui.wait_for_session("caught up", |session| !session.is_replaying());
    open_from_menu(&mut ui, MENU);
}

fn no_export(ui: &mut Harness) {
    ui.click("session-menu");
    ui.settle();
    ui.act(|w, cx| {
        let labels = menu_labels(w);
        assert!(!labels.is_empty() && !labels.iter().any(|item| item == MENU));
        w.press("escape", cx);
    });
}

fn select_full_by_keyboard(ui: &mut Harness) {
    ui.click("session-menu");
    ui.settle();
    ui.act(|w, cx| {
        let rows = menu_labels(w);
        let index = rows
            .iter()
            .position(|row| row == MENU)
            .expect("export item");
        for _ in 0..=index {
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
            ..script()
        },
    );
    let prompts = Prompts::mount(&mut ui);
    ui.open_old_session();
    open_from_menu(&mut ui, MENU);
    let dir = tempfile::tempdir().expect("folder");
    let (_, answer) = prompts.choose(&mut ui, &dir.path().join("file.html"));
    let app = ui.app.clone();
    ui.act(|window, cx| {
        app.update(cx, |app, cx| {
            crate::app::export::detached(
                rho_ui_core::Detached::Unloaded,
                app,
                &SessionKey::local("old"),
                window,
                cx,
            );
        });
    });
    ui.settle();
    ui.wait_until("unload cancels the held download", |_, _, _| {
        answer.is_closed()
    });
    ui.act(|w, _| assert!(is_visible(w, "export-error") && !is_usable(w, SAVE)));
    assert_eq!(fs::read_dir(dir.path()).expect("local folder").count(), 0);
}

/// An attach may have ended while the draft was still in the composer.
#[test]
fn promotion_does_not_revive_a_detached_draft() {
    let mut ui = Harness::start("detached-draft", script());
    ui.open_draft();
    let key = draft_session(&mut ui).expect("open draft");
    let app = ui.app.clone();
    ui.act(|window, cx| {
        app.update(cx, |app, cx| {
            crate::app::export::detached(rho_ui_core::Detached::Behind, app, &key, window, cx);
        });
    });
    ui.send("report");
    ui.wait_for_session("promoted", |session| session.id() == &key.id);
    no_export(&mut ui);
    assert_eq!(ui.fake().attaches(key.id.as_str()), 1);
}

/// In a page, which has no picker, the browser saves the conversation, but
/// only one that came whole, for a session that hasn't changed since.
#[test]
fn a_page_saves_only_a_whole_export() {
    let mut ui = Harness::start(
        "export-page",
        Script {
            replay_turns: 20,
            ..script()
        },
    );
    let kept = crate::download::kept::Kept::default();
    ui.cx.update(|cx| {
        cx.set_global(crate::keys::AsPage);
        cx.set_global(kept.clone());
    });
    ui.open_old_session();
    open_from_menu(&mut ui, MENU);
    let ask = |ui: &mut Harness| {
        ui.click(SAVE);
        ui.wait_for_daemon("download", FakeDaemon::export_requested);
    };
    ask(&mut ui);
    let (_, answer) = ui.fake().take_export().expect("requested");
    let sha256 = [0; 32];
    deliver(
        &answer,
        TranscriptReceipt {
            sha256,
            ..receipt()
        },
    );
    ui.wait_until("it isn't what Rho sent", |w, _, _| {
        is_usable(w, SAVE) && is_visible(w, "export-error")
    });
    ui.click("Markdown");
    ask(&mut ui);
    let (_, answer) = ui.fake().take_export().expect("requested");
    deliver(&answer, receipt());
    ui.wait_until("saved", |w, _, _| !is_visible(w, SAVE));
    let saved = vec![("Conversation.md".to_owned(), b"abc".to_vec())];
    assert_eq!(*kept.0.borrow(), saved);

    open_from_menu(&mut ui, MENU);
    ask(&mut ui);
    let (_, called_off) = ui.fake().take_export().expect("requested");
    let app = ui.app.clone();
    let downloads = |ui: &mut Harness| ui.cx.update(|cx| app.read(cx).downloads(cx));
    assert!(downloads(&mut ui), "an update of the server waits for it");
    ui.click("export-cancel");
    ui.wait_until("transfer closed", |_, _, _| called_off.is_closed());
    assert!(!downloads(&mut ui));
    ui.settle();
    open_from_menu(&mut ui, MENU);
    ask(&mut ui);
    let (_, cut_off) = ui.fake().take_export().expect("requested");
    ui.fake().restart();
    ui.wait_until("the restart", |w, _, _| {
        is_visible(w, "export-error") && !is_usable(w, SAVE)
    });
    ui.wait_until("transfer closed", |_, _, _| cut_off.is_closed());
    assert_eq!(*kept.0.borrow(), saved);
}
