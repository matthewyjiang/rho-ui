//! What the user typed for a machine and hasn't sent or saved outlives the
//! machine's leaving the settings, but for a removal in the same app.

use std::sync::Arc;

use futures::channel::mpsc;
use gpui_kit::component::input::Rope;
use rho_ui_core::{
    fake_bridge::FakeBridge,
    fake_daemon::{MeshMethods, StreamPart},
};

use super::bridge_keys::{open, open_with, renew, Shared, DEVBOX, TOKEN};
use super::machines::inspect_machine;
use super::settings_stick::close_settings;
use super::unsent_input::{board, option, wait_for_choice};
use super::*;
use crate::{
    unsaved_files::{FileKey, Forms, Loaded, Typed},
    unsent::Unsent,
};

const HALF: &str = "half a message";
const DRAFT: &str = "try the other fix";
const EDIT: &str = "one\ntwo and more\n";

/// Something typed for each of a machine's places that hold what isn't sent
/// or saved.
struct Work {
    machine: MachineId,
    session: SharedString,
    file: FileKey,
}

impl Work {
    /// Types it for `machine`, which `daemon` runs.
    fn leave(ui: &mut Harness, machine: &str, daemon: &FakeDaemon) -> Self {
        let work = Self {
            machine: machine.into(),
            session: format!("session-{machine}-s1").into(),
            file: FileKey {
                machine: machine.into(),
                path: "/w/a/notes.txt".to_owned(),
            },
        };
        let app = ui.app.clone();
        ui.choose_new("Session");
        pick_project(ui, format!("project-{machine}:/w/b").leak());
        ui.wait_until("the draft", draft_at(work.machine.clone(), "/w/b"));
        ui.type_in(DRAFT);

        work.open(ui);
        ui.send("stream");
        ui.wait_for_session("its turn", |session| session.state().is_busy());
        let session = ui.session().id().clone();
        daemon.stream(&session, StreamPart::Surface("ask", "board", &board()));
        let later = option("merge_choice", 1);
        ui.wait_until("the board", |window, _, _| {
            is_visible(window, later.clone())
        });
        ui.act(|window, cx| window.click(later, cx));
        wait_for_choice(ui);
        daemon.stream(&session, StreamPart::Done(""));
        ui.wait_for_session("the turn's end", |session| {
            session.state() == &RunState::Idle
        });
        ui.type_in(HALF);

        ui.cx.update(|cx| {
            let files = app.read(cx).unsaved_files().clone();
            files.update(cx, |files, cx| {
                let held = Arc::new(Loaded::new("one\ntwo\n"));
                let forms = Forms::default();
                let (folder, text) = (Path::new("/w/a"), Rope::from(EDIT));
                let held = (Some(&held), &forms);
                files.typed(&work.file, folder, held, &text, Typed::Text, cx)
            })
        });
        ui.cx.advance_clock(Duration::from_secs(2));
        ui.settle();
        work
    }

    fn open(&self, ui: &mut Harness) {
        // Its rows stay while it connects, but don't open.
        let there = self.machine.clone();
        ui.wait_until("the machine", |_, cx, app| {
            matches!(
                app.machine_status(&there, cx),
                Some(MachineStatus::Ready { .. })
            )
        });
        let row = self.session.clone();
        ui.wait_until("the session's row", |window, _, _| {
            is_visible(window, row.clone())
        });
        ui.act(|window, cx| window.click(row, cx));
        ui.wait_for_session("its history", |session| !session.is_replaying());
    }

    fn assert_left(&self, ui: &mut Harness, after: &str) {
        let left = self.left(ui);
        assert_eq!(
            left, [true; 4],
            "message, choice, draft, edit after {after}"
        );
    }

    /// Which of the message, the choice, the draft and the edit are there,
    /// once the machine is.
    fn left(&self, ui: &mut Harness) -> [bool; 4] {
        ui.cx.advance_clock(Duration::from_secs(2));
        ui.settle();
        self.open(ui);
        ui.settle();
        let app = ui.app.clone();
        let mut left = [false; 4];
        ui.act(|window, cx| {
            let app = app.read(cx);
            let view = app.active_session().expect("the session is open").read(cx);
            let chosen = window.try_find(option("merge_choice", 1));
            let edit = app.unsaved_files().read(cx).get(&self.file);
            left = [
                view.composer_prompt(cx).text() == HALF,
                chosen.is_some_and(|it| it.checked() == Some(true)),
                window.try_find_by_label(DRAFT).is_some(),
                edit.is_some_and(|edit| edit.text == *EDIT),
            ];
        });
        left
    }
}

/// The project on `machine` that a draft is for.
fn project_on(machine: &str) -> Projects {
    let mut projects = Projects::default();
    projects.add(Place::new(machine.into(), "/w/b"));
    projects
}

/// Follows the settings file, as the desktop app does, but only as it is
/// told of a change.
fn follow(ui: &mut Harness, shared: &Shared) -> mpsc::UnboundedSender<()> {
    let (sender, mut changes) = mpsc::unbounded();
    let file = shared.settings();
    ui.cx.update(|cx| {
        cx.spawn(async move |cx| crate::settings::follow::take(&file, &mut changes, cx).await)
            .detach();
    });
    sender
}

/// While the settings file is broken, blank or gone, the machine stays as it
/// is. An older copy, or one cut short where it still reads, takes it off the
/// list as a removal would, until the file is right again. Neither costs
/// anything typed, or the token.
#[test]
fn a_settings_file_that_loses_a_machine_for_a_while_costs_no_work() {
    let (shared, bridge) = Shared::revoking();
    keep(&shared.remote, &["s1"]);
    let mut ui = open_with(
        "returns-file",
        &shared.settings(),
        &shared.keychain,
        project_on(DEVBOX),
    );
    let changes = follow(&mut ui, &shared);
    close_settings(&mut ui);
    let work = Work::leave(&mut ui, DEVBOX, &shared.remote);
    let (devices, token) = (bridge.devices(), shared.token(&bridge));
    assert!(token.is_some());
    let good = format!("ui_scale = 100\n{}", shared.text());
    let states: [(&str, Option<&[u8]>, bool); 7] = [
        ("unreadable", Some(b"machine.\xff\xfe = "), true),
        ("garbled", Some(b"{{{ not = settings\n"), true),
        ("blank", Some(b""), true),
        ("gone", None, true),
        (
            "half written",
            Some(&good.as_bytes()[..good.len() / 3]),
            true,
        ),
        ("cut short", Some(b"ui_scale = 100\nui_font = In"), false),
        ("an older copy", Some(b"ui_scale = 100\n"), false),
    ];
    for (state, text, stays) in states {
        match text {
            Some(text) => std::fs::write(shared.settings(), text).expect("the file"),
            None => std::fs::remove_file(shared.settings()).expect("the file"),
        }
        hear(&mut ui, &changes);
        let listed = |ui: &mut Harness| {
            let there = work.machine.clone();
            let app = ui.app.clone();
            ui.cx.update(|cx| {
                matches!(
                    app.read(cx).machine_status(&there, cx),
                    Some(MachineStatus::Ready { .. })
                )
            })
        };
        assert_eq!(listed(&mut ui), stays, "{state}");
        let title = "127.0.0.1 was removed elsewhere";
        ui.act(|window, _| {
            let says = window.try_find_by_label(title).is_some();
            assert!(!(stays && says), "{state}");
        });
        assert_eq!(bridge.devices(), devices, "{state}");
        assert_eq!(shared.token(&bridge), token, "{state}");
        std::fs::write(shared.settings(), &good).expect("the file");
        hear(&mut ui, &changes);
        work.assert_left(&mut ui, state);
    }
}

/// Has the app hear of what the settings file says now.
fn hear(ui: &mut Harness, changes: &mpsc::UnboundedSender<()>) {
    changes.unbounded_send(()).expect("the app follows it");
    for _ in 0..3 {
        ui.cx.advance_clock(Duration::from_secs(1));
        ui.settle();
    }
}

/// Another machine has the name of the one that left: it shows nothing that
/// was typed for that, which is back with the very Rho it was typed for, at
/// another address by then. Meanwhile an update waits, and the database
/// doesn't keep what may never be back.
#[test]
fn work_waits_for_the_same_rho_until_the_app_closes() {
    let (shared, _bridge) = Shared::revoking();
    keep(&shared.remote, &["s1"]);
    let mut ui = open_with(
        "returns-another",
        &shared.settings(),
        &shared.keychain,
        project_on(DEVBOX),
    );
    let changes = follow(&mut ui, &shared);
    close_settings(&mut ui);
    let work = Work::leave(&mut ui, DEVBOX, &shared.remote);
    let holds = |ui: &mut Harness| {
        let app = ui.app.clone();
        ui.cx.update(|cx| app.read(cx).loses_text(cx))
    };
    assert!(!holds(&mut ui));
    std::fs::write(shared.settings(), "ui_scale = 100\n").expect("the file");
    hear(&mut ui, &changes);
    assert!(holds(&mut ui));
    for table in ["unsent", "unsent_inputs", "unsaved_files", "projects"] {
        let count = format!("SELECT count(*) FROM {table}");
        let rows = ui.state.query(&count, [], |row| row.get::<_, i64>(0));
        assert_eq!(rows, [0], "{table}");
    }

    let other = FakeDaemon::start(Script {
        mesh: MeshMethods::Served,
        ..Script::default()
    });
    keep(&other, &["s1"]);
    let another = FakeBridge::set_up(&other, TOKEN);
    let moved = FakeBridge::set_up(&shared.remote, TOKEN);
    for (there, left) in [(&another, [false; 4]), (&moved, [true; 4])] {
        let address = there.address();
        let account = work.machine.token_account(&address);
        let kept = shared.keychain.keep_token(&account, TOKEN);
        kept.expect("a memory keychain");
        let listed = format!("machine.{DEVBOX}.bridge = {address}\n");
        std::fs::write(shared.settings(), listed).expect("the file");
        hear(&mut ui, &changes);
        assert_eq!(work.left(&mut ui), left, "{address}");
        if left == [false; 4] {
            // Its removal costs the other's work nothing.
            remove(&mut ui, &shared);
        }
    }
    assert!(!holds(&mut ui));
}

/// Another app gives the machine another token, moves it to another address
/// and renames it: nothing typed here is lost.
#[test]
fn a_machine_changed_elsewhere_costs_no_work() {
    let (shared, first) = Shared::revoking();
    keep(&shared.remote, &["s1"]);
    let mut ui = open_with(
        "returns-changed",
        &shared.settings(),
        &shared.keychain,
        project_on(DEVBOX),
    );
    let mut two = open("returns-changes-it", &shared.settings(), &shared.keychain);
    let client = StateDb::in_memory();
    for ui in [&mut ui, &mut two] {
        ui.cx
            .update(|cx| cx.set_global(crate::machines::ClientId::load(&client)));
    }
    let changes = follow(&mut ui, &shared);
    close_settings(&mut ui);
    let work = Work::leave(&mut ui, DEVBOX, &shared.remote);
    renew(&mut two, &first);
    hear(&mut ui, &changes);
    work.assert_left(&mut ui, "another token");
    let moved = FakeBridge::set_up(&shared.remote, TOKEN);
    renew(&mut two, &moved);
    hear(&mut ui, &changes);
    work.assert_left(&mut ui, "another address");
    let named = format!("{}machine.{DEVBOX}.label = Box\n", shared.text());
    std::fs::write(shared.settings(), named).expect("the file");
    hear(&mut ui, &changes);
    work.assert_left(&mut ui, "another name");
}

/// As in the desktop app, in a page.
#[cfg(unix)]
#[test]
fn a_page_keeps_work_over_the_same_changes() {
    use crate::serve::in_process::InProcess;
    use rho_ui_core::server::wire::LinkedAsk;

    let server = InProcess::start();
    let (shared, bridge) = Shared::revoking();
    keep(&shared.remote, &["s1"]);
    let add = LinkedAsk::Add {
        pairing: bridge.pairing_code(bridge.address().as_str(), DEVBOX),
        trust: None,
    };
    let id = gpui_kit::block_on(server.target.ask_linked(add)).expect("the code adds it");
    let id = id.id.to_string();
    let local = FakeDaemon::start(Script::default());
    let mut ui = Harness::open_with(
        "returns-page",
        local.target(),
        Some(local),
        Machines {
            projects: project_on(&id),
            server: Some(server.target.clone()),
            window: Some(size(px(1200.), px(1500.))),
            ..Machines::default()
        },
    );
    let hears = |ui: &mut Harness, text: &str| {
        ui.cx.update(|cx| Settings::take_over(text, cx));
        ui.settle();
    };
    hears(&mut ui, &server.text());
    let work = Work::leave(&mut ui, &id, &shared.remote);
    for (state, text) in [("blank", ""), ("an older copy", "ui_scale = 100\n")] {
        hears(&mut ui, text);
        hears(&mut ui, &server.text());
        work.assert_left(&mut ui, state);
    }
    let renew = LinkedAsk::Renew {
        id: id.as_str().into(),
        pairing: bridge.pairing_code(bridge.address().as_str(), DEVBOX),
        trust: None,
    };
    let _ = gpui_kit::block_on(server.target.ask_linked(renew)).expect("another token");
    hears(&mut ui, &server.text());
    work.assert_left(&mut ui, "another token");
    let moved = FakeBridge::set_up(&shared.remote, TOKEN);
    let renew = LinkedAsk::Renew {
        id: id.as_str().into(),
        pairing: moved.pairing_code(moved.address().as_str(), DEVBOX),
        trust: None,
    };
    let _ = gpui_kit::block_on(server.target.ask_linked(renew)).expect("another address");
    hears(&mut ui, &server.text());
    work.assert_left(&mut ui, "another address");
    let named = format!("{}machine.{id}.label = Box\n", server.text());
    hears(&mut ui, &named);
    work.assert_left(&mut ui, "another name");
}

/// Another app removes the machine, and its unsent work from the database
/// they share. What was typed here is back with the machine.
/// Removed here, the machine leaves nothing.
#[test]
fn work_is_lost_only_to_a_removal_in_the_same_app() {
    let (shared, bridge) = Shared::revoking();
    keep(&shared.remote, &["s1"]);
    let mut ui = open_with(
        "returns-removed",
        &shared.settings(),
        &shared.keychain,
        project_on(DEVBOX),
    );
    let changes = follow(&mut ui, &shared);
    close_settings(&mut ui);
    let work = Work::leave(&mut ui, DEVBOX, &shared.remote);
    let listed = shared.text();
    let write = |ui: &mut Harness, text: &str| {
        std::fs::write(shared.settings(), text).expect("the file");
        hear(ui, &changes);
    };
    write(&mut ui, crate::settings::EMPTY);
    let title = "127.0.0.1 was removed elsewhere";
    ui.wait_until(title, |window, _, _| {
        window.try_find_by_label(title).is_some()
    });
    ui.shot("elsewhere");
    let kept = ui.state.clone();
    Unsent::load(kept.clone()).forget_machine(&work.machine);
    kept.execute("DELETE FROM unsaved_files", []);
    write(&mut ui, &listed);
    work.assert_left(&mut ui, "a removal elsewhere");
    let edits = || {
        kept.query("SELECT text FROM unsaved_files", [], |row| {
            row.get::<_, String>(0)
        })
    };
    assert_eq!(edits(), [EDIT]);

    remove(&mut ui, &shared);
    // The removal took its token along.
    let account = work.machine.token_account(&bridge.address());
    let kept = shared.keychain.keep_token(&account, TOKEN);
    kept.expect("a memory keychain");
    write(&mut ui, &listed);
    assert_eq!(work.left(&mut ui), [false; 4], "after a removal here");
}

/// Removes devbox in the app.
fn remove(ui: &mut Harness, shared: &Shared) {
    open_settings(ui);
    open_settings_page(ui, "Machines");
    inspect_machine(ui, DEVBOX);
    ui.click("remove-machine-devbox");
    ui.click("confirm-ok");
    ui.wait_until("it is removed", |_, _, _| {
        !shared.text().contains("machine.")
    });
    close_settings(ui);
}

/// The machine is listed again but can't connect, and the user removes it
/// then: what waited for it doesn't come back with it later.
#[test]
fn a_removal_before_the_machine_connects_ends_the_wait() {
    let (shared, bridge) = Shared::revoking();
    keep(&shared.remote, &["s1"]);
    let mut ui = open_with(
        "returns-offline",
        &shared.settings(),
        &shared.keychain,
        project_on(DEVBOX),
    );
    let changes = follow(&mut ui, &shared);
    close_settings(&mut ui);
    let work = Work::leave(&mut ui, DEVBOX, &shared.remote);
    let listed = shared.text();
    std::fs::write(shared.settings(), crate::settings::EMPTY).expect("the file");
    hear(&mut ui, &changes);
    // Nothing answers there any more.
    drop(bridge);
    std::fs::write(shared.settings(), &listed).expect("the file");
    hear(&mut ui, &changes);
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let status = app.read(cx).machine_status(&work.machine, cx);
        assert!(!matches!(status, Some(MachineStatus::Ready { .. })));
        assert!(app.read(cx).loses_text(cx), "its work waits");
    });
    remove(&mut ui, &shared);
    let moved = FakeBridge::set_up(&shared.remote, TOKEN);
    let address = moved.address();
    let account = work.machine.token_account(&address);
    let kept = shared.keychain.keep_token(&account, TOKEN);
    kept.expect("a memory keychain");
    let there = format!("machine.{DEVBOX}.bridge = {address}\n");
    std::fs::write(shared.settings(), there).expect("the file");
    hear(&mut ui, &changes);
    assert_eq!(work.left(&mut ui), [false; 4]);
}

/// A machine that leaves with nothing but its projects: an update waits for
/// them too, and they are back with it.
#[test]
fn projects_alone_wait_for_their_machine() {
    let (shared, _bridge) = Shared::revoking();
    let mut ui = open_with(
        "returns-projects",
        &shared.settings(),
        &shared.keychain,
        project_on(DEVBOX),
    );
    let changes = follow(&mut ui, &shared);
    close_settings(&mut ui);
    let listed = shared.text();
    for (text, waits) in [(crate::settings::EMPTY, true), (listed.as_str(), false)] {
        std::fs::write(shared.settings(), text).expect("the file");
        hear(&mut ui, &changes);
        let app = ui.app.clone();
        ui.wait_until("the projects", |_, cx, app| {
            let there = app.projects(cx).iter().any(|root| !root.machine.is_local());
            there != waits
        });
        ui.cx
            .update(|cx| assert_eq!(app.read(cx).loses_text(cx), waits, "{text}"));
    }
}
