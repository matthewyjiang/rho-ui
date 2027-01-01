//! The New session page: its question and way out, the quiet row under its
//! composer, and its project window, with no project yet, filtered to one,
//! and on a machine rho-ui can't reach (`draft.rs`, `project_picker.rs`).

use rho_ui_core::{AwayReason, DaemonId, DaemonIdentity, LinkState};

use super::*;

/// The way out under the question moves the draft to No project, where
/// the page asks what to build anywhere and offers the window back; a
/// project picked there moves it back.
#[test]
fn the_way_out_leaves_the_project_and_the_window_brings_one_back() {
    let rho_home = tempfile::tempdir().expect("a rho home");
    let daemon = FakeDaemon::start(Script::default());
    let machines = Machines {
        projects: Projects::of(["/w/a"]),
        rho_home: Some(rho_home.path().to_path_buf()),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("ns-way-out", daemon.target(), Some(daemon), machines);
    ui.choose_new("Session");
    pick_project(&mut ui, "project-local:/w/a");
    ui.wait_until("the draft in /w/a", draft_in(Path::new("/w/a")));

    ui.click("draft-no-project");
    ui.wait_until("the draft in no project", |_, cx, app| {
        app.draft().is_some_and(|draft| {
            let draft = draft.read(cx);
            draft.in_no_project(cx) && draft.session_key().is_some()
        })
    });
    assert_eq!(
        ui.label("draft-headline").as_deref(),
        Some("What should we build?")
    );
    ui.cx.advance_clock(Duration::from_millis(300));
    shots(&mut ui, "no-project");

    ui.click("draft-pick-project");
    ui.wait_until("the window", |window, _, _| {
        is_visible(window, "project-picker")
    });
    ui.click("project-local:/w/a");
    ui.settle();
    ui.wait_until("the draft back in /w/a", draft_in(Path::new("/w/a")));
    assert_eq!(
        ui.label("draft-headline").as_deref(),
        Some("What should we build in a?")
    );
    // A narrow window keeps the page whole.
    scale_window(&mut ui, 100, (560., 720.));
    shots(&mut ui, "narrow");
    open_project_window(&mut ui);
    ui.cx.advance_clock(Duration::from_millis(300));
    shots(&mut ui, "narrow-window");
}

/// On a phone, New session leaves the keyboard down, over the projects and
/// once one is picked.
#[test]
fn new_session_leaves_a_phones_keyboard_down() {
    let daemon = FakeDaemon::start(Script::default());
    let projects = Projects::of(["/w/a", "/w/b"]);
    let mut ui = Harness::open("ns-phone", daemon.target(), Some(daemon), projects);
    ui.cx.update(|cx| cx.set_global(crate::keys::AsPage));
    history::tap(&mut ui, &"empty-new-session".into());
    ui.wait_until("the window", |window, _, _| {
        is_visible(window, "project-local:/w/b")
    });
    ui.settle();
    ui.act(|window, cx| assert!(!window.has_focused_input(cx), "over the projects"));
    // A tablet's own keyboard searches them.
    ui.act(|window, cx| window.press("b->b", cx));
    ui.wait_until("the match alone", |window, _, _| {
        is_visible(window, "project-local:/w/b") && !is_visible(window, "project-local:/w/a")
    });
    history::tap(&mut ui, &"project-local:/w/b".into());
    ui.settle();
    ui.wait_until("the draft in /w/b", draft_in(Path::new("/w/b")));
    ui.act(|window, cx| assert!(!window.has_focused_input(cx), "on the draft"));
}

/// The rest of a key goes on in no message, whatever takes the keyboard
/// from its field: a tap beside a provider's key, the draft moving, as
/// when a clone lands, under that key or one typed in Settings, or its
/// session starting.
#[test]
fn a_half_typed_key_goes_on_in_no_message() {
    let script = Script {
        signed_out: true,
        ..Script::default()
    };
    let daemon = FakeDaemon::start(script);
    let projects = Projects::of(["/w/a", "/w/b"]);
    let mut ui = Harness::open("ns-key", daemon.target(), Some(daemon), projects);
    // GPUI tells of a focus that moves only in the active window.
    ui.act(|window, _| window.activate_window());
    ui.choose_new("Session");
    ui.wait_until("the window", |window, _, _| {
        is_visible(window, "project-local:/w/a")
    });
    ui.click("project-local:/w/a");
    let signs_in = |ui: &mut Harness| {
        ui.wait_until("the sign-in card", |window, _, _| {
            is_visible(window, "sign-in-key")
        });
        ui.settle();
        // Asked for, the message box ends the last case's key.
        ui.act(|window, cx| window.press("secondary-l", cx));
    };
    let app = ui.app.clone();
    let move_to = |ui: &mut Harness, root: &str| {
        ui.act(|window, cx| {
            let draft = app.read(cx).draft().expect("a draft");
            draft.update(cx, |draft, cx| {
                draft.move_to_project(Place::local(root), window, cx);
            });
        });
    };
    let assert_unwritten = |ui: &mut Harness, case: &str| {
        ui.act(|window, cx| window.press("k->k", cx));
        ui.act(|_, cx| {
            let draft = app.read(cx).draft().expect("a draft");
            assert!(!draft.read(cx).has_message(cx), "{case}");
        });
    };

    signs_in(&mut ui);
    ui.click("sign-in-key");
    ui.act(|window, cx| window.input("sk-", cx));
    move_to(&mut ui, "/w/b");
    assert_unwritten(&mut ui, "the draft moved");

    signs_in(&mut ui);
    open_settings(&mut ui);
    move_to(&mut ui, "/w/a");
    assert_unwritten(&mut ui, "the draft moved under Settings");
    // The first empties its search, which has the letter.
    ui.act(|window, cx| window.press("escape", cx));
    ui.act(|window, cx| window.press("escape", cx));
    ui.settle();
    ui.act(|window, _| assert!(!is_visible(window, "settings-view"), "Settings closed"));

    signs_in(&mut ui);
    ui.cx.update(|cx| cx.set_global(crate::keys::AsPage));
    history::tap(&mut ui, &"sign-in-key".into());
    ui.act(|window, cx| window.input("sk-", cx));
    for case in ["tapped beside it", "tapped twice"] {
        history::tap(&mut ui, &"draft-headline".into());
        assert_unwritten(&mut ui, case);
    }
    history::tap(&mut ui, &"draft-headline".into());
    move_to(&mut ui, "/w/b");
    assert_unwritten(&mut ui, "tapped beside it, then the draft moved");

    signs_in(&mut ui);
    history::tap(&mut ui, &"sign-in-key".into());
    ui.act(|window, cx| window.input("sk-", cx));
    history::tap(&mut ui, &"open-limits".into());
    ui.wait_until("Limits", |window, _, _| is_usable(window, "limits-back"));
    history::tap(&mut ui, &"limits-back".into());
    ui.settle();
    assert_unwritten(&mut ui, "Limits opened and closed");

    // The message waits for its session, whose view then takes over.
    ui.fake().hold(Answers::Attaches);
    move_to(&mut ui, "/w/a");
    signs_in(&mut ui);
    ui.act(|window, cx| {
        window.input("hello", cx);
        window.press("enter", cx);
    });
    ui.click("sign-in-key");
    ui.act(|window, cx| window.input("sk-", cx));
    ui.fake().release(Answers::Attaches);
    ui.wait_until("the session", |_, _, app| app.active_session().is_some());
    ui.act(|window, cx| window.press("k->k", cx));
    assert_eq!(ui.composer_text(), "", "the session started");
}

/// Nor as the user picks another runtime or project for the draft it is
/// typed in, until they ask for the message box.
#[test]
fn a_pick_beside_a_half_typed_key_starts_no_message() {
    for page in [false, true] {
        let daemon = FakeDaemon::start(Script {
            signed_out: true,
            ..Script::default()
        });
        let projects = Projects::of(["/w/a", "/w/b"]);
        let mut ui = Harness::open("ns-key-pick", daemon.target(), Some(daemon), projects);
        ui.act(|window, _| window.activate_window());
        if page {
            ui.cx.update(|cx| cx.set_global(crate::keys::AsPage));
        }
        let app = ui.app.clone();
        let press = |ui: &mut Harness, id: &'static str| {
            ui.wait_until(id, |window, _, _| is_usable(window, id));
            ui.settle();
            if page {
                history::tap(ui, &id.into());
            } else {
                ui.click(id);
            }
        };
        let message = |ui: &mut Harness| {
            ui.settle();
            ui.act(|window, cx| window.press("k->k", cx));
            let draft = ui.cx.update(|cx| app.read(cx).draft().expect("a draft"));
            ui.cx
                .update(|cx| draft.read(cx).composer_prompt(cx).text().to_owned())
        };
        press(&mut ui, "new");
        click_menu_item(&mut ui, "Session");
        press(&mut ui, "project-local:/w/a");

        press(&mut ui, "sign-in-key");
        ui.act(|window, cx| window.input("sk-", cx));
        press(&mut ui, "title-project");
        if page {
            // A tap opens the project's card, which has the button.
            press(&mut ui, "project-card-start");
        }
        press(&mut ui, "project-local:/w/b");
        assert_eq!(message(&mut ui), "", "another project, page: {page}");

        press(&mut ui, "sign-in-key");
        ui.act(|window, cx| window.input("sk-", cx));
        let draft = ui.cx.update(|cx| app.read(cx).draft().expect("a draft"));
        let mut reached = false;
        for _ in 0..40 {
            ui.act(|window, cx| window.press("tab", cx));
            ui.act(|window, cx| reached = draft.read(cx).on_message(window, cx));
            if reached {
                break;
            }
        }
        assert!(reached, "Tab gets to the message, page: {page}");

        press(&mut ui, "sign-in-key");
        ui.act(|window, cx| window.input("sk-", cx));
        press(&mut ui, "config-panel");
        press(&mut ui, "model-claude-code/sonnet");
        assert_eq!(message(&mut ui), "", "another runtime, page: {page}");

        ui.act(|window, cx| window.press("secondary-l", cx));
        assert_eq!(message(&mut ui), "k", "asked for, page: {page}");
    }
}

/// Types half a provider's key in Settings, which is open, and closes it
/// with a click outside: Escape empties the key's box first.
fn half_type_and_close(ui: &mut Harness) {
    open_settings_page(ui, "Models");
    ui.click("providers-add");
    ui.act(|window, cx| window.input("other", cx));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("the key box", |window, _, _| {
        is_visible(window, "providers-fake-other-key-save")
    });
    ui.act(|window, cx| window.input("sk-", cx));
    ask_first::click_outside(ui);
    ui.settle();
    ui.act(|window, _| assert!(!is_visible(window, "settings-view"), "Settings closed"));
}

/// Nor does it go on in the answer to a question the agent asks then.
#[test]
fn a_question_takes_no_keyboard_from_a_half_typed_key() {
    let mut ui = Harness::start("ns-key-question", Script::default());
    ui.act(|window, _| window.activate_window());
    ui.click("session-local-old");
    ui.wait_until("the session", |window, _, _| {
        is_usable(window, "config-panel")
    });
    ui.fake().hold(Answers::Prompts);
    ui.send("questions");
    open_settings(&mut ui);
    half_type_and_close(&mut ui);
    ui.fake().release(Answers::Prompts);
    ui.wait_for_session("the question", |session| !session.inputs().is_empty());
    let app = ui.app.clone();
    ui.act(|window, cx| {
        let view = app.read(cx).active_session().expect("a session");
        assert!(view.read(cx).view_focus_handle().is_focused(window));
    });
}

/// Nor as Settings closes over a key typed there, though the message had
/// the keyboard before; a press on the message box has it back.
#[test]
fn a_key_half_typed_in_settings_starts_no_message() {
    for page in [false, true] {
        let mut ui = Harness::start("ns-key-settings", Script::default());
        ui.act(|window, _| window.activate_window());
        if page {
            ui.cx.update(|cx| cx.set_global(crate::keys::AsPage));
        }
        ui.click("session-local-old");
        ui.wait_until("the session", |window, _, _| {
            is_usable(window, "config-panel")
        });
        ui.type_in("hi");
        if page {
            history::tap(&mut ui, &"open-settings".into());
            ui.settle();
        } else {
            open_settings(&mut ui);
        }
        half_type_and_close(&mut ui);
        ui.act(|window, cx| window.press("k->k", cx));
        assert_eq!(ui.composer_text(), "hi", "page: {page}");
        // A key before the frame that would show the box with the keyboard.
        let app = ui.app.clone();
        ui.act(|window, cx| {
            let view = app.read(cx).active_session().expect("a session");
            let composer = view.read(cx).composer_focus_handle(cx);
            window.focus(&composer, cx);
            let key = gpui_kit::Keystroke::parse("k->k").expect("a key");
            window.dispatch_keystroke(key, cx);
        });
        assert_eq!(ui.composer_text(), "hi", "at once, page: {page}");

        let mut field = None;
        ui.act(|window, _| field = Some(window.find_by_label("Prompt").bounds().center()));
        ask_first::click_at(&mut ui, field.expect("the message box"));
        ui.act(|window, cx| window.press("k->k", cx));
        assert!(ui.composer_text().contains('k'), "pressed, page: {page}");
    }
}

/// However many projects the window lists, No project stays in sight
/// under them, and picks no project.
#[test]
fn no_project_stays_in_sight_under_a_long_list() {
    let paths: Vec<String> = (0..12).map(|n| format!("/w/p{n:02}")).collect();
    let daemon = FakeDaemon::start(Script::default());
    let mut ui = Harness::open(
        "ns-long-list",
        daemon.target(),
        Some(daemon),
        Projects::of(paths.iter().map(String::as_str)),
    );
    ui.choose_new("Session");
    ui.wait_until("the window", |window, _, _| {
        is_visible(window, "project-picker")
    });
    ui.cx.advance_clock(Duration::from_millis(300));
    ui.frame();
    ui.act(|window, _| {
        let picker = bounds(window, "project-picker").expect("the window");
        let rows: Vec<_> = paths
            .iter()
            .filter_map(|path| window.try_find(format!("project-local:{path}")))
            .filter(gpui_kit::test::ElementSnapshot::visible)
            .map(|row| row.bounds())
            .collect();
        assert!(rows.len() < paths.len(), "the list scrolls");
        let none = bounds(window, "project-none").expect("No project");
        assert!(none.bottom() <= picker.bottom(), "in the window");
        assert!(
            rows.iter().all(|row| row.bottom() <= none.top()),
            "under the projects"
        );
    });
    // With projects already, the launch's DIR doesn't join them.
    let app = ui.app.clone();
    ui.act(|_, cx| assert_eq!(app.read(cx).projects(cx).len(), 12, "only the twelve"));
    ui.click("project-none");
    ui.settle();
    ui.wait_until("the draft in no project", |window, cx, app| {
        !is_visible(window, "project-picker")
            && app
                .draft()
                .is_some_and(|draft| draft.read(cx).in_no_project(cx))
    });
}

/// Launched with no DIR and no project yet, New session is the No project
/// page, wherever rho-ui was launched from: no project in the title bar, a
/// session in the scratch root, and an offer to add a project, which opens
/// the folder chooser. The launch folder doesn't become a project.
#[test]
fn with_no_dir_and_no_project_new_session_starts_in_no_project() {
    let rho_home = tempfile::tempdir().expect("a rho home");
    let launched = tempfile::tempdir().expect("a terminal's folder");
    let daemon = FakeDaemon::start(Script::default());
    let machines = Machines {
        rho_home: Some(rho_home.path().to_path_buf()),
        dir: Some(LaunchDir::Default(Some(launched.path().to_path_buf()))),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("ns-first-run", daemon.target(), Some(daemon), machines);
    ui.choose_new("Session");
    ui.wait_until("the page's offer", |window, _, _| {
        is_visible(window, "draft-add-project")
    });
    let scratch = platform::canonicalize(rho_home.path())
        .expect("the rho home")
        .join("scratch");
    ui.wait_until("the draft's session in the scratch root", |_, cx, app| {
        app.draft().is_some_and(|draft| {
            let draft = draft.read(cx);
            draft.in_no_project(cx) && draft.cwd().path == scratch && draft.session_key().is_some()
        })
    });
    assert_eq!(ui.fake().cwd("new-1"), Some(scratch), "its one session");
    ui.act(|window, _| {
        assert!(!is_visible(window, "project-picker"), "nothing to pick");
    });
    assert_eq!(
        ui.label("draft-headline").as_deref(),
        Some("What should we build?")
    );
    assert_eq!(ui.label("title-project-names"), None, "no project named");
    let app = ui.app.clone();
    ui.act(|_, cx| {
        assert!(app.read(cx).projects(cx).is_empty(), "no project added");
    });
    ui.cx.advance_clock(Duration::from_millis(300));
    shots(&mut ui, "page");
    // New session again keeps this empty draft and its session.
    let draft = |cx: &App| app.read(cx).draft().map(|draft| draft.entity_id());
    let before = ui.cx.update(|cx| draft(cx));
    ui.choose_new("Session");
    ui.settle();
    assert_eq!(ui.cx.update(|cx| draft(cx)), before, "the same draft");
    assert_eq!(ui.fake().cwd("new-2"), None, "no second session");
    ui.click("draft-add-project");
    ui.click("choose-project-folder");
    ui.wait_until("the folder chooser", |window, _, _| {
        is_visible(window, "folder-add")
    });
}

/// Launched as `rho-ui DIR` with no project yet, New session makes DIR the
/// first project and starts there, with no window to pick it from.
#[test]
fn with_a_dir_and_no_project_new_session_starts_in_it() {
    let dir = tempfile::tempdir().expect("a folder to work in");
    let dir = platform::canonicalize(dir.path()).expect("it resolves");
    let name = dir
        .file_name()
        .and_then(|name| name.to_str())
        .expect("a UTF-8 name")
        .to_owned();
    let daemon = FakeDaemon::start(Script::default());
    let machines = Machines {
        dir: Some(LaunchDir::Given(dir.clone())),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("ns-first-dir", daemon.target(), Some(daemon), machines);
    ui.choose_new("Session");
    ui.wait_until("the draft's session in DIR", |_, cx, app| {
        app.draft().is_some_and(|draft| {
            let draft = draft.read(cx);
            draft.cwd().path == dir && draft.session_key().is_some()
        })
    });
    ui.wait_until("DIR, a project", |_, cx, app| {
        app.projects(cx).contains(&Place::local(&dir))
    });
    assert_eq!(
        ui.label("draft-headline"),
        Some(format!("What should we build in {name}?"))
    );
    assert_eq!(ui.label("title-project-names"), Some(name));
    ui.act(|window, _| {
        assert!(!is_visible(window, "project-picker"), "no window");
    });
    assert_eq!(ui.fake().cwd("new-1"), Some(dir), "its one session");
}

/// With the sidebar filtered to one project, New session starts there
/// with no window.
#[test]
fn the_sidebar_filtered_to_one_project_skips_the_window() {
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1"]);
    let mut ui = Harness::open(
        "ns-filtered",
        daemon.target(),
        Some(daemon),
        Projects::of(["/w/a", "/w/b"]),
    );
    ui.click("sidebar-filter");
    ui.wait_until("the filter", |window, _, _| {
        is_visible(window, "filter-project-local:/w/b")
    });
    ui.click("filter-project-local:/w/b");
    ui.act(|window, cx| window.press("escape", cx));
    ui.settle();
    ui.choose_new("Session");
    ui.wait_until("the draft in /w/b", draft_in(Path::new("/w/b")));
    ui.act(|window, _| {
        assert!(!is_visible(window, "project-picker"), "no window");
    });
    // Its one session opened there, not elsewhere first.
    ui.wait_until("its session", |_, cx, app| {
        app.draft()
            .is_some_and(|draft| draft.read(cx).session_key().is_some())
    });
    assert_eq!(ui.fake().cwd("new-1").as_deref(), Some(Path::new("/w/b")));
}

/// Opens the app on this machine and `gone`, whose socket no daemon
/// answers, with `projects`, and waits until the sidebar says rho-ui can't
/// reach it.
fn open_with_gone(name: &'static str, projects: Projects) -> Harness {
    let daemon = FakeDaemon::start(Script::default());
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("gone")];
    let mut ui = Harness::open_with(
        name,
        daemon.target(),
        Some(daemon),
        Machines {
            projects,
            settings,
            remote_sockets: vec![("gone".to_owned(), PathBuf::from("/nonexistent/rho.sock"))],
            ..Machines::default()
        },
    );
    ui.wait_until("gone unreachable", |window, _, _| {
        is_visible(window, "retry-gone")
    });
    ui
}

/// A project on a machine rho-ui can't reach lists, dimmed and tagged so,
/// and neither a click nor Enter picks it.
#[test]
fn a_project_on_a_machine_rho_ui_cant_reach_cant_be_picked() {
    let mut projects = Projects::of(["/w/a"]);
    projects.add(Place::new(MachineId::remote("gone"), "/srv/far"));
    let mut ui = open_with_gone("ns-unreachable", projects);
    ui.choose_new("Session");
    ui.wait_until("the far project", |window, _, _| {
        is_visible(window, "project-gone:/srv/far")
    });
    ui.act(|window, _| {
        let tag = window
            .within("project-gone:/srv/far")
            .find("machine-tag-gone");
        assert_eq!(tag.label(), Some("gone · can't reach"));
    });
    ui.cx.advance_clock(Duration::from_millis(300));
    shots(&mut ui, "window");
    ui.act(|window, cx| window.click("project-gone:/srv/far", cx));
    ui.settle();
    ui.act(|window, cx| window.input("far", cx));
    ui.wait_until("far, selected", |_, cx, app| {
        selected_project(cx, app).as_deref() == Some("project-gone:/srv/far")
    });
    ui.act(|window, cx| window.press("enter", cx));
    ui.settle();
    ui.act(|window, _| {
        assert!(is_visible(window, "project-picker"), "it picked nothing");
    });
    ui.wait_until("the draft still here", draft_in(&std::env::temp_dir()));
}

/// A draft on a machine rho-ui can't reach says why under its composer,
/// and its window lists its projects at their checkouts on a machine it
/// reaches, which picking moves the draft to.
#[test]
fn a_draft_on_a_machine_rho_ui_cant_reach_says_why_and_offers_a_reachable_checkout() {
    let gone = Place::new(MachineId::remote("gone"), "/srv/far");
    let mut projects = Projects::of(["/w/far"]);
    projects.add(gone.clone());
    let mut ui = open_with_gone("ns-unreachable-draft", projects);
    ui.choose_new("Session");
    close_project_window(&mut ui);
    let app = ui.app.clone();
    ui.act(|window, cx| {
        let draft = app.read(cx).draft().expect("a draft");
        draft.update(cx, |draft, cx| draft.move_to_project(gone, window, cx));
    });
    ui.wait_until("why, under the composer", |window, _, _| {
        label_of(window, "draft-machine-note")
            .is_some_and(|note| note.starts_with("Can't reach gone"))
    });
    ui.cx.advance_clock(Duration::from_millis(300));
    shots(&mut ui, "page");
    open_project_window(&mut ui);
    ui.act(|window, _| {
        assert!(!is_visible(window, "project-gone:/srv/far"));
        // Tagged with the machine picking it moves the draft to, which
        // rho-ui reaches.
        let tag = window
            .within("project-local:/w/far")
            .find("machine-tag-local");
        assert_eq!(tag.label(), Some("local"));
    });
    pick_project(&mut ui, "project-local:/w/far");
    ui.wait_until("the draft here", draft_in(Path::new("/w/far")));
    ui.act(|window, _| {
        assert!(!is_visible(window, "draft-machine-note"));
    });
}

/// A search left in the window is gone when it opens again, so Enter keeps
/// the draft's project rather than taking what the search found.
#[test]
fn the_window_opens_with_no_search_on_the_drafts_project() {
    let daemon = FakeDaemon::start(Script::default());
    let mut ui = Harness::open(
        "ns-search-reset",
        daemon.target(),
        Some(daemon),
        Projects::of(["/w/a", "/w/b"]),
    );
    ui.choose_new("Session");
    pick_project(&mut ui, "project-local:/w/a");
    ui.wait_until("the draft in /w/a", draft_in(Path::new("/w/a")));
    open_project_window(&mut ui);
    ui.act(|window, cx| window.input("b", cx));
    ui.wait_until("only b", |window, _, _| {
        !is_visible(window, "project-local:/w/a")
    });
    close_project_window(&mut ui);
    open_project_window(&mut ui);
    ui.wait_until("a, selected", |window, cx, app| {
        is_visible(window, "project-local:/w/a")
            && selected_project(cx, app).as_deref() == Some("project-local:/w/a")
    });
    ui.act(|window, cx| window.press("enter", cx));
    ui.settle();
    ui.wait_until("the draft still in /w/a", draft_in(Path::new("/w/a")));
}

/// A project on another machine than the draft's is tagged with its
/// machine, and its right-click menu offers to clone it to the draft's from
/// its origin.
#[test]
fn a_project_elsewhere_offers_to_clone_it_to_the_drafts_machine() {
    let checkout = tempfile::tempdir().expect("a checkout");
    let repo = rho_ui_core::platform::canonicalize(checkout.path()).expect("it resolves");
    let git = |args: &[&str]| crate::local::test::git(&repo, args);
    git(&["init", "-q", "-b", "main"]);
    // Never fetched: the workstation holds its clones.
    let origin = format!("file://{}/widgets", repo.display());
    git(&["remote", "add", "origin", &origin]);
    let local = FakeDaemon::start(Script::default());
    let remote = FakeDaemon::start(Script::default());
    remote.hold(Answers::Clones);
    let DaemonTarget::Socket(remote_socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    keep(&remote, &["s1"]);
    let mut workstation = RemoteMachine::new("workstation");
    workstation.label = "Workstation".to_owned();
    let mut settings = Settings::default();
    settings.machines = vec![workstation];
    let mut projects = Projects::default();
    projects.add(Place::new(MachineId::remote("workstation"), "/srv/app"));
    projects.add(Place::local(&repo));
    let mut ui = Harness::open_with(
        "ns-clone-to",
        local.target(),
        Some(local),
        Machines {
            projects,
            settings,
            remote_sockets: vec![("workstation".to_owned(), remote_socket)],
            ..Machines::default()
        },
    );
    ui.wait_until("the workstation's session", |window, _, _| {
        is_visible(window, "session-workstation-s1")
    });
    ui.choose_new("Session");
    pick_project(&mut ui, "project-workstation:/srv/app");
    ui.wait_until(
        "the draft on the workstation",
        draft_at(MachineId::remote("workstation"), "/srv/app"),
    );
    open_project_window(&mut ui);
    let row: &'static str = format!("project-local:{}", repo.display()).leak();
    // Named after its origin once git read it: the menu offers a clone
    // only then, and is built as it opens.
    ui.wait_until("this machine's checkout, read", |window, _, _| {
        label_of(window, row).is_some_and(|name| name.ends_with("widgets"))
    });
    ui.act(|window, _| {
        let tag = window.within(row).try_find("machine-tag-local");
        assert!(tag.is_some(), "tagged with its machine");
    });
    ui.settle();
    shots(&mut ui, "clone-here");
    scale_window(&mut ui, 150, (1200., 800.));
    shots(&mut ui, "clone-here-150");
    scale_window(&mut ui, 100, (1200., 800.));
    ui.act(|window, cx| window.right_click(row, cx));
    ui.wait_until("Clone to Workstation", |window, _, _| {
        window
            .find_all_by_label("Clone to Workstation")
            .iter()
            .any(gpui_kit::test::ElementSnapshot::visible)
    });
    ui.cx.advance_clock(Duration::from_millis(300));
    ui.frame();
    shots(&mut ui, "menu");
    click_menu_item(&mut ui, "Clone to Workstation");
    ui.wait_until("the clone asked", |_, _, _| {
        remote.waiting(Answers::Clones) == 1
    });
    ui.wait_until("the sidebar shows the running clone", |w, _, _| {
        !w.find_all_by_label("Cloning widgets on Workstation…")
            .is_empty()
    });
    // Past the menu's and the window's motion.
    ui.cx.advance_clock(Duration::from_millis(300));
    ui.frame();
    shots(&mut ui, "cloning");
}

/// Send during a machine switch must never run in the old checkout. It
/// waits for the new machine's clone, then reaches that checkout once.
#[test]
fn send_waits_for_the_machine_to_clone_the_project() {
    let root = tempfile::tempdir().unwrap();
    let root = rho_ui_core::platform::canonicalize(root.path()).unwrap();
    let git = |dir: &Path, args: &[&str]| crate::local::test::git(dir, args);
    git(&root, &["init", "-q", "-b", "main", "widgets"]);
    git(&root, &["init", "-q", "-b", "main", "local"]);
    let local = root.join("local");
    let origin = format!("file://{}/widgets", root.display());
    git(&local, &["remote", "add", "origin", &origin]);
    let here = FakeDaemon::start(Script::default());
    let there = FakeDaemon::start(Script::default());
    there.hold(Answers::Clones);
    let DaemonTarget::Socket(socket) = there.target() else {
        panic!("expected socket")
    };
    keep(&there, &["s1"]);
    let mut machine = RemoteMachine::new("studio");
    machine.label = "Studio".into();
    machine.clone_folder = root.join("clones").display().to_string();
    let mut settings = Settings::default();
    settings.machines = vec![machine];
    let mut ui = Harness::open_with(
        "ns-auto-clone",
        here.target(),
        Some(here),
        Machines {
            settings,
            projects: Projects::of([local.clone()]),
            remote_sockets: vec![("studio".into(), socket)],
            ..Machines::default()
        },
    );
    ui.wait_until("connected", |w, _, _| is_visible(w, "session-studio-s1"));
    ui.click("new-session");
    open_project_window(&mut ui);
    let row: &'static str = format!("project-local:{}", local.display()).leak();
    ui.wait_until("origin", |w, _, _| {
        label_of(w, row).is_some_and(|s| s.ends_with("widgets"))
    });
    pick_project(&mut ui, row);
    ui.wait_until("local checkout", draft_in(&local));
    ui.click("project-machine");
    ui.wait_until("other machine", |w, _, _| is_visible(w, "machine-studio"));
    ui.settle();
    shots(&mut ui, "machine-menu");
    scale_window(&mut ui, 150, (1200., 800.));
    shots(&mut ui, "machine-menu-150");
    scale_window(&mut ui, 100, (1200., 800.));
    ui.click("machine-studio");
    ui.wait_until("cloning", |_, _, _| there.waiting(Answers::Clones) == 1);
    ui.type_in("where is this running?");
    ui.act(|w, cx| w.press("enter", cx));
    ui.wait_until("waiting for the checkout", |_, cx, app| {
        app.draft()
            .is_some_and(|view| view.read(cx).waits_to_send())
    });
    assert_eq!(ui.fake().prompts("new-1"), 0);
    there.release(Answers::Clones);
    ui.wait_until("sent on studio", |_, _, _| there.prompts("new-1") == 1);
    assert_eq!(there.cwd("new-1"), Some(root.join("clones/widgets")));
    assert_eq!(ui.fake().prompts("new-1"), 0);
}

/// A project on a machine asleep, as a machine linked with it says, lists
/// with its moon, dimmed, and can't be picked: rho-ui opens a draft's
/// session through the machine's own daemon.
#[test]
fn a_project_on_a_machine_asleep_cant_be_picked() {
    let mac = DaemonId::new("00000000-0000-4000-8000-000000000002").expect("a UUID");
    let local = FakeDaemon::start(Script::default());
    let workstation = DaemonId::new("00000000-0000-4000-8000-000000000001").expect("a UUID");
    local.set_identity(DaemonIdentity::new(workstation, "workstation"));
    let since = u64::try_from(crate::time::now_unix() - 600).unwrap_or_default();
    let asleep = LinkState::Asleep {
        since,
        reason: AwayReason::Sleep,
    };
    local.set_links(vec![(DaemonIdentity::new(mac.clone(), "mac"), asleep)]);
    let db = StateDb::in_memory();
    db.set(Key::MachineDaemons, &format!("mac\t{mac}"));
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("mac")];
    let mut projects = Projects::of(["/w/a"]);
    projects.add(Place::new(MachineId::remote("mac"), "/m/far"));
    let mut ui = Harness::open_on(
        "ns-asleep",
        local.target(),
        Some(local),
        Machines {
            projects,
            settings,
            ..Machines::default()
        },
        db,
    );
    ui.choose_new("Session");
    ui.wait_until("the mac's project, asleep", |window, _, _| {
        label_of(window, "machine-tag-mac").as_deref() == Some("mac, asleep")
    });
    ui.cx.advance_clock(Duration::from_millis(300));
    shots(&mut ui, "window");
    ui.act(|window, cx| window.click("project-mac:/m/far", cx));
    ui.settle();
    ui.act(|window, _| {
        assert!(is_visible(window, "project-picker"), "it picked nothing");
    });
    ui.wait_until("the draft still here", draft_in(&std::env::temp_dir()));
}

/// A clone that lands after the draft moved elsewhere joins the list but
/// leaves the draft where it went.
#[test]
fn a_clone_that_lands_after_the_draft_moved_only_joins_the_list() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let dir = rho_ui_core::platform::canonicalize(dir.path()).expect("it resolves");
    crate::local::test::git(&dir, &["init", "-q", "-b", "main", "thing"]);
    let folder = dir.join("clones");
    let mut settings = Settings::default();
    settings.local_clone_folder = folder.display().to_string();
    let daemon = FakeDaemon::start(Script::default());
    let mut ui = Harness::open_with(
        "ns-late-clone",
        daemon.target(),
        Some(daemon),
        Machines {
            projects: Projects::of(["/w/a"]),
            settings,
            ..Machines::default()
        },
    );
    ui.choose_new("Session");
    pick_project(&mut ui, "project-local:/w/a");
    ui.wait_until("the draft in /w/a", draft_in(Path::new("/w/a")));
    open_project_window(&mut ui);
    let url = format!("file://{}/thing", dir.display());
    ui.act(|window, cx| window.input(&url, cx));
    ui.wait_until("offer", |window, _, _| {
        is_visible(window, "project-clone-url")
    });
    ui.click("project-clone-url");
    ui.wait_until("Clone", |window, _, _| is_visible(window, "project-clone"));
    ui.settle();
    // Closing the dialog lets the clone continue in the background.
    ui.fake().hold(Answers::Clones);
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_daemon("the clone asked", |fake| fake.waiting(Answers::Clones) == 1);
    ui.click("add-project-close");
    ui.settle();
    ui.act(|window, cx| window.click("draft-no-project", cx));
    ui.wait_until("the draft in no project", |_, cx, app| {
        app.draft()
            .is_some_and(|draft| draft.read(cx).in_no_project(cx))
    });
    ui.fake().release(Answers::Clones);
    let clone = folder.join("thing");
    ui.wait_until("the clone on the list", move |_, cx, app| {
        app.projects(cx).contains(&Place::local(&clone))
    });
    ui.wait_until("the success notice", |w, _, _| {
        label_of(w, "notice-words").is_some_and(|title| title.contains("ready for sessions"))
    });
    ui.settle();
    ui.wait_until("the draft in no project", |_, cx, app| {
        app.draft()
            .is_some_and(|draft| draft.read(cx).in_no_project(cx))
    });
}

/// A clone whose draft the user left still shows in the sidebar, whose line
/// opens the project window on it. When it fails, it says so where they are
/// now, and the notice stays until they dismiss it.
#[test]
fn a_clone_that_fails_after_its_draft_went_says_so_until_dismissed() {
    use gpui_kit::component::WindowExt as _;

    let dir = tempfile::tempdir().expect("a temporary directory");
    let mut settings = Settings::default();
    settings.local_clone_folder = dir.path().join("clones").display().to_string();
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1"]);
    let mut ui = Harness::open_with(
        "ns-failed-clone",
        daemon.target(),
        Some(daemon),
        Machines {
            projects: Projects::of(["/w/a"]),
            settings,
            ..Machines::default()
        },
    );
    ui.wait_until("the sidebar", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.choose_new("Session");
    open_project_window(&mut ui);
    let url = format!("file://{}/nothing-here", dir.path().display());
    ui.act(|window, cx| window.input(&url, cx));
    ui.wait_until("offer", |window, _, _| {
        is_visible(window, "project-clone-url")
    });
    ui.click("project-clone-url");
    ui.wait_until("Clone", |window, _, _| is_visible(window, "project-clone"));
    ui.settle();
    ui.fake().hold(Answers::Clones);
    ui.act(|window, cx| window.press("enter", cx));
    ui.act(|window, cx| window.press("escape", cx));
    ui.wait_for_daemon("the clone asked", |fake| fake.waiting(Answers::Clones) == 1);
    ui.click("session-local-s1");
    ui.wait_for_session("s1", |session| session.id().as_str() == "s1");
    let line: SharedString = format!("clone-local:{url}").into();
    assert!(ui
        .label(line.clone())
        .is_some_and(|s| s.starts_with("Cloning nothing-here on ")));
    ui.settle();
    shots(&mut ui, "runs");
    ui.toggle_pane("toggle-sidebar");
    shots(&mut ui, "runs-rail");
    ui.toggle_pane("rail-clones");
    let clicked = line.clone();
    ui.act(|window, cx| window.click(clicked, cx));
    ui.wait_until("the project window on the clone", |window, _, _| {
        is_visible(window, "add-project") && is_visible(window, "add-project-preview")
    });
    ui.settle();
    shots(&mut ui, "window-again");
    ui.act(|w, cx| w.press("escape", cx));
    ui.settle();
    assert_eq!(ui.fake().waiting(Answers::Clones), 1, "none started again");
    ui.fake().release(Answers::Clones);
    let notices = |ui: &mut Harness| {
        ui.cx
            .update_window(ui.window, |_, window, cx| window.notifications(cx).len())
            .expect("the window is open")
    };
    ui.poll(
        WAIT,
        "the notice",
        |ui| {
            ui.frame();
            notices(ui) == 1
        },
        Harness::labels_seen,
    );
    // Kit's own notices go after 5 s.
    for _ in 0..20 {
        ui.cx.advance_clock(Duration::from_secs(1));
        ui.frame();
    }
    assert_eq!(notices(&mut ui), 1, "it stays");
    assert_eq!(ui.label(line), None, "it runs no more");
    ui.shot("notice");
    ui.click("review-clone");
    ui.wait_until("the failed request", |w, _, _| {
        is_visible(w, "add-project-error")
    });
    ui.settle();
    shots(&mut ui, "review");
    crate::local::test::git(dir.path(), &["init", "-q", "-b", "main", "nothing-here"]);
    ui.click("project-clone");
    ui.wait_until("the retry added the project", |_, cx, app| {
        app.projects(cx)
            .iter()
            .any(|p| p.path.ends_with("nothing-here"))
    });
}

/// Space checks projects in the window, and their checkboxes show: the
/// first checked is where the session starts, the others join it, and one
/// on another machine can't. Start in opens the session reaching them all,
/// and the page and its title bar name them; the window opens on them
/// checked again, and in a typed path Space types a space. Moved to
/// another machine, the session starts in its checkouts of them.
#[test]
fn space_checks_several_projects_for_one_session() {
    let local = FakeDaemon::start(Script::default());
    let remote = FakeDaemon::start(Script::default());
    let DaemonTarget::Socket(remote_socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    let mut workstation = RemoteMachine::new("workstation");
    workstation.label = "Workstation".to_owned();
    let mut settings = Settings::default();
    settings.machines = vec![workstation];
    // The session refuses an added folder that isn't there.
    let folder = tempfile::tempdir().expect("a temporary directory");
    let b = folder.path().join("b");
    std::fs::create_dir(&b).expect("project b");
    let b = platform::canonicalize(&b).expect("project b");
    let b_row: &'static str = format!("project-local:{}", b.display()).leak();
    let b_check: &'static str = format!("{b_row}-check").leak();
    // The workstation holds a and b too, and a folder whose name has a
    // space.
    let there = MachineId::remote("workstation");
    let [ws_a, ws_b, spaced] = ["ws/a", "ws/b", "x y"].map(|name| {
        let dir = folder.path().join(name);
        std::fs::create_dir_all(&dir).expect("a folder");
        platform::canonicalize(&dir).expect("a folder")
    });
    let mut projects = Projects::of([PathBuf::from("/w/a"), b.clone()]);
    projects.add(Place::new(there.clone(), "/srv/app"));
    projects.add(Place::new(there.clone(), &ws_a));
    projects.add(Place::new(there.clone(), &ws_b));
    let mut ui = Harness::open_with(
        "ns-several",
        local.target(),
        Some(local),
        Machines {
            projects,
            settings,
            remote_sockets: vec![("workstation".to_owned(), remote_socket)],
            ..Machines::default()
        },
    );
    ui.choose_new("Session");
    pick_project(&mut ui, "project-local:/w/a");
    ui.wait_until("the draft in /w/a", draft_in(Path::new("/w/a")));
    open_project_window(&mut ui);
    ui.wait_until("a, selected", |_, cx, app| {
        selected_project(cx, app).as_deref() == Some("project-local:/w/a")
    });
    ui.cx.advance_clock(Duration::from_millis(300));
    ui.act(|window, _| assert!(is_visible(window, "close"), "the window's ×"));
    shots(&mut ui, "window");

    ui.act(|window, cx| window.press("space", cx));
    ui.wait_until("a checked, and checkboxes", |window, _, _| {
        checked(window, "project-local:/w/a") == Some(true) && is_visible(window, b_check)
    });
    ui.click(b_check);
    // The workstation's project can't join a session on this machine.
    ui.act(|window, cx| window.click("project-workstation:/srv/app", cx));
    ui.settle();
    ui.act(|window, _| {
        assert_eq!(checked(window, b_row), Some(true));
        assert_eq!(checked(window, "project-workstation:/srv/app"), Some(false));
        assert!(is_visible(window, "project-picker"), "nothing picked");
    });
    assert_eq!(ui.label("project-start").as_deref(), Some("Start in a + b"));
    shots(&mut ui, "checked");

    ui.click("project-start");
    ui.settle();
    ui.wait_until("the draft's session reaching b", |_, cx, app| {
        app.draft().is_some_and(|draft| {
            let draft = draft.read(cx);
            draft.cwd().path == Path::new("/w/a") && draft.session_key().is_some()
        })
    });
    let app = ui.app.clone();
    let session = ui.cx.update(|cx| {
        let draft = app.read(cx).draft().expect("the draft");
        draft.read(cx).session_key().expect("its session").id
    });
    assert_eq!(ui.fake().added_dirs(session.as_str()), Some(vec![b]));
    assert_eq!(
        ui.label("draft-headline").as_deref(),
        Some("What should we build in a and b?")
    );
    assert_eq!(ui.label("title-project-names").as_deref(), Some("a + b"));
    ui.cx.advance_clock(Duration::from_millis(300));
    shots(&mut ui, "page");

    open_project_window(&mut ui);
    ui.act(|window, _| {
        assert_eq!(checked(window, "project-local:/w/a"), Some(true));
        assert_eq!(checked(window, b_row), Some(true));
    });
    space_in_a_typed_path(&mut ui, &spaced);
    close_project_window(&mut ui);

    on_the_workstation(&mut ui, &remote, &there, [&ws_a, &ws_b]);
}

/// Moves the draft checked in a and b to the workstation, from the page's
/// machine menu: the session starts in its checkout of a, `ws_a`, and
/// reaches its b, `ws_b`, on `remote`, its daemon.
fn on_the_workstation(
    ui: &mut Harness,
    remote: &FakeDaemon,
    there: &MachineId,
    [ws_a, ws_b]: [&Path; 2],
) {
    ui.click("project-machine");
    ui.wait_until("the machine menu", |window, _, _| {
        is_visible(window, "machine-workstation")
    });
    ui.click("machine-workstation");
    let on = there.clone();
    ui.wait_until(
        "the draft's session on the workstation",
        move |_, cx, app| {
            app.draft().is_some_and(|draft| {
                draft
                    .read(cx)
                    .session_key()
                    .is_some_and(|key| key.machine == on)
            })
        },
    );
    let app = ui.app.clone();
    let session = ui.cx.update(|cx| {
        let draft = app.read(cx).draft().expect("the draft");
        draft.read(cx).session_key().expect("its session").id
    });
    assert_eq!(
        remote.added_dirs(session.as_str()),
        Some(vec![ws_b.to_path_buf()])
    );
    assert_eq!(ui.label("title-project-names").as_deref(), Some("a + b"));
    let cwd = ui.cx.update(|cx| {
        app.read(cx)
            .draft()
            .expect("the draft")
            .read(cx)
            .cwd()
            .clone()
    });
    assert_eq!(cwd, Place::new(there.clone(), ws_a));
}

/// In a typed path, Space types a space: typing `spaced`'s path with one
/// lists that folder to add.
fn space_in_a_typed_path(ui: &mut Harness, spaced: &Path) {
    let typed = format!("{}/x", spaced.parent().expect("its folder").display());
    ui.act(|window, cx| window.input(&typed, cx));
    ui.act(|window, cx| window.press("space-> ", cx));
    ui.act(|window, cx| window.input("y", cx));
    // Its path, with the home folder as `~` where the temporary folder is
    // in it, as on Windows.
    let ending = format!(
        "{}{}",
        std::path::MAIN_SEPARATOR,
        spaced.file_name().expect("a name").to_string_lossy()
    );
    ui.wait_until("the typed folder, its space in", move |window, _, _| {
        window
            .try_find("project-typed")
            .and_then(|row| row.label().map(|label| label.ends_with(&ending)))
            .unwrap_or(false)
    });
    // Past the window's fade in.
    ui.cx.advance_clock(Duration::from_millis(300));
    shots(ui, "typed");
    // The field's own × clears the search; the window's, at the same spot,
    // gives way to it.
    ui.act(|window, _| {
        assert!(is_visible(window, "clean"), "the search's ×");
        assert!(!is_visible(window, "close"), "one × at a time");
    });
}

/// A project saved on another system, whose folder isn't absolute on this
/// one, says so on its own row; the machine's other projects are still
/// read.
#[test]
fn a_project_that_cant_be_read_says_why_and_the_others_still_show() {
    let foreign = if cfg!(windows) {
        "me/project"
    } else {
        r"C:\Users\me\project"
    };
    let root = tempfile::tempdir().expect("a project");
    let good = platform::canonicalize(root.path()).expect("the project");
    std::fs::write(good.join("favicon.svg"), "<svg/>").expect("its icon");
    let daemon = FakeDaemon::start(Script::default());
    let mut ui = Harness::open(
        "ns-unread",
        daemon.target(),
        Some(daemon),
        Projects::of([foreign.into(), good.clone()]),
    );
    // The window lists the projects, which has them read.
    ui.choose_new("Session");
    ui.wait_until("the good project's icon", |_, cx, app| {
        app.project_icon(&Place::local(good.clone()), cx).is_some()
    });
    let mark = format!("project-local:{foreign}-unread");
    ui.wait_until("the warning", |window, _, _| {
        is_visible(window, mark.clone())
    });
    ui.act(|window, _| {
        let fine = format!("project-local:{}", good.display());
        assert!(is_visible(window, fine.clone()), "the good project");
        assert!(!is_visible(window, format!("{fine}-unread")), "no warning");
    });
    // Past the window's fade.
    ui.settle();
    ui.act(|window, cx| window.hover(mark.clone(), cx));
    // Past the tooltip's delay.
    ui.cx.advance_clock(Duration::from_secs(1));
    shots(&mut ui, "tip");
    scale_window(&mut ui, 100, (720., 600.));
    ui.shot("narrow");
}

/// Whether the last drawn frame highlights a row of the project window's
/// first `rows`, as the keyboard's.
fn highlights_a_row(window: &mut Window, rows: usize) -> bool {
    let picker = window.within("project-picker");
    (0..rows).any(|row| {
        let id = SharedString::from(format!("list-item-{}", IndexPath::new(row)));
        picker.find(id).selected() == Some(true)
    })
}

/// Tab out of the project window's search takes the keyboard's highlight
/// off its row at once, not when something else has the window drawn.
#[test]
fn tab_out_of_the_project_search_clears_its_highlight() {
    let daemon = FakeDaemon::start(Script::default());
    let projects = Projects::of(["/w/a", "/w/b", "/w/c"]);
    let mut ui = Harness::open("ns-blur", daemon.target(), Some(daemon), projects);
    // GPUI tells of focus moving only in the active window, as the user's is.
    ui.act(|window, _| window.activate_window());
    ui.choose_new("Session");
    ui.wait_until("the window", |window, _, _| {
        is_visible(window, "project-local:/w/b")
    });
    ui.act(|window, cx| window.press("down", cx));
    ui.act(|window, _| assert!(highlights_a_row(window, 3), "the keyboard's row"));
    let tab = gpui_kit::Keystroke::parse("tab").expect("a key");
    // Not `press`, which draws whether or not the app asked to.
    ui.cx
        .update_window(ui.window, |_, window, cx| {
            window.dispatch_keystroke(tab, cx);
            assert!(!window.has_focused_input(cx), "Tab left the search");
        })
        .expect("window is open");
    ui.cx
        .update_window(ui.window, |_, window, _| {
            assert!(!highlights_a_row(window, 3), "no row is the keyboard's");
        })
        .expect("window is open");
}

/// A background clone may add the checkout, but can't take the next
/// keystroke from the session being written in.
#[test]
fn finishing_a_closed_clone_keeps_the_session_and_its_keyboard() {
    check_closed_clone("ns-closed-palette", |ui| {
        ui.act(|w, cx| w.dispatch_action(Box::new(crate::keys::AddProject), cx));
    });
}

#[test]
fn finishing_a_clone_in_another_draft_keeps_the_keyboard() {
    check_closed_clone("ns-closed-draft", |ui| {
        ui.type_in("save this draft");
        ui.click("draft-add-project");
    });
}

fn check_closed_clone(name: &'static str, open: impl FnOnce(&mut Harness)) {
    let root = tempfile::tempdir().unwrap();
    let path = rho_ui_core::platform::canonicalize(root.path()).unwrap();
    crate::local::test::git(&path, &["init", "-q", "-b", "main", "widgets"]);
    let mut settings = Settings::default();
    settings.local_clone_folder = path.join("clones").display().to_string();
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1"]);
    daemon.hold(Answers::Clones);
    let mut ui = Harness::open_with(
        name,
        daemon.target(),
        Some(daemon),
        Machines {
            dir: Some(LaunchDir::Default(Some(path.clone()))),
            rho_home: Some(path.join("rho")),
            settings,
            ..Machines::default()
        },
    );
    ui.wait_until("saved session", |w, _, _| is_visible(w, "session-local-s1"));
    ui.click("new-session");
    ui.wait_until("empty draft", |w, _, _| is_visible(w, "draft-add-project"));
    open(&mut ui);
    ui.wait_until("add a project", |w, _, _| is_visible(w, "add-project"));
    ui.settle();
    let link = format!("file://{}/widgets", path.display());
    ui.act(|w, cx| w.input(&link, cx));
    ui.settle();
    ui.click("project-clone");
    ui.wait_for_daemon("clone started", |fake| fake.waiting(Answers::Clones) == 1);
    ui.click("add-project-close");
    ui.settle();
    ui.click("session-local-s1");
    ui.wait_for_session("saved session", |session| session.id().as_str() == "s1");
    ui.type_in("still ");
    ui.fake().release(Answers::Clones);
    let to = Place::local(path.join("clones/widgets"));
    ui.wait_until("the project added", |_, cx, app| {
        app.projects(cx).contains(&to)
    });
    // The notice slides in from outside the window on the test clock.
    ui.settle();
    ui.act(|w, cx| {
        assert!(is_visible(w, "notice-words"));
        w.input("here", cx);
    });
    assert_eq!(ui.composer_text(), "still here");
}
