//! Settings → Machines and About: the list of machines beside the
//! inspector, and the controls each machine has, as assistive technology
//! names them (`settings_view/machines.rs`, `settings_view/about.rs`).

use crate::machine_icon::MachineIcon;

use super::*;

/// Shows machine `id` in the Machines page's inspector, from its row.
pub(super) fn inspect_machine(ui: &mut Harness, id: &str) {
    let row = SharedString::from(format!("machine-row-{id}"));
    let name = SharedString::from(format!("machine-name-{id}"));
    ui.wait_until(&format!("{id}'s row"), |window, _, _| {
        is_visible(window, row.clone())
    });
    ui.act(|window, cx| window.click(row.clone(), cx));
    ui.wait_until(&format!("{id} in the inspector"), |window, _, _| {
        is_visible(window, name.clone())
    });
}

/// Shows the form to add a machine.
pub(super) fn open_add_machine(ui: &mut Harness) {
    ui.click("machines-add");
    ui.wait_until("the form to add a machine", |window, _, _| {
        is_visible(window, "add-machine")
    });
}

/// Trust is an explicit decision. Even then, a rejected login must not
/// save the machine, and switching to a pairing code keeps the SSH draft.
#[test]
fn trust_only_accepts_the_host_key_not_the_machine() {
    use rho_ui_core::fake_sshd::{ClientKey, FakeSshd, HostKey};

    let home = tempfile::tempdir().expect("fake home");
    let sshd = FakeSshd::start(home.path());
    let local = FakeDaemon::start(Script::default());
    let mut ui = Harness::open_with(
        "add-connect",
        local.target(),
        Some(local),
        Machines {
            remote_ssh: vec![
                (
                    "node0".into(),
                    sshd.target_with(HostKey::Unknown, &[ClientKey::Refused]),
                ),
                (
                    "node1".into(),
                    sshd.target_with(HostKey::Changed, &[ClientKey::Accepted]),
                ),
            ],
            ..Machines::default()
        },
    );
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    open_add_machine(&mut ui);
    shots(&mut ui, "ssh");
    super::bridge::paste_into(&mut ui, "new-machine-host", "node0");
    ui.click("add-machine");
    ui.wait_until("fingerprint", |window, _, _| {
        window
            .try_find("new-machine-note")
            .and_then(|note| note.label().map(|s| s.contains("SHA256:")))
            == Some(true)
    });
    shots(&mut ui, "trust");
    scale_window(&mut ui, 100, (390., 844.));
    ui.shot("trust-phone");
    ui.click("add-machine");
    ui.wait_until("login refused", |window, _, _| {
        is_visible(window, "use-pairing-code")
    });
    shots(&mut ui, "rejected");
    ui.click("use-pairing-code");
    shots(&mut ui, "code");
    ui.click("install-command");
    shots(&mut ui, "install");
    scale_window(&mut ui, 100, (1200., 800.));
    super::bridge::choose_reach(&mut ui, "SSH");
    ui.act(|window, _| assert_eq!(window.find("new-machine-host").value(), Some("node0")));
    super::bridge::paste_into(&mut ui, "new-machine-host", "node1");
    ui.click("add-machine");
    ui.wait_until("a changed key has no trust button", |window, _, _| {
        is_visible(window, "new-machine-note") && !is_visible(window, "add-machine")
    });
    shots(&mut ui, "changed");
    ui.cx
        .update(|cx| assert_eq!(cx.global::<Settings>().machines.len(), 0));
}

/// Shows settings sync in the Machines page's inspector.
pub(super) fn open_sync(ui: &mut Harness) {
    ui.click("machines-sync");
    ui.wait_until("settings sync", |window, _, _| {
        is_visible(window, "machine-picker-from")
    });
}

/// In the smallest window the page stays in the dialog in either view.
/// Short toolbar labels retain the full action names. Selecting a link
/// keeps both ends and its status visible; Unlink scrolls into reach.
#[test]
fn the_page_fits_the_smallest_window() {
    use super::machine_graph::assert_revealed;
    use super::machine_links::{chip, linking, node, open_machines};
    use gpui_kit::{point, ScrollDelta};
    let local = FakeDaemon::start(linking());
    let remote = FakeDaemon::start(linking());
    local.link_with(&remote);
    let mut ui = open_machines(
        "machines-smallest",
        &local,
        &[("box", Some(&remote))],
        // `main.rs`'s smallest window.
        size(px(720.), px(480.)),
        StateDb::in_memory(),
    );
    // Inside the dialog across, and, `down`, above its foot.
    let in_dialog = |window: &Window, id: ElementId, down: bool| {
        let dialog = window.find("settings-view").bounds();
        let bounds = window.find(id).bounds();
        bounds.right() <= dialog.right() && (!down || bounds.bottom() <= dialog.bottom())
    };
    ui.wait_until("the link", |window, _, _| {
        is_visible(window, chip("local", "box"))
    });
    ui.settle();
    ui.shot("nothing-selected");
    let tools = [
        "machines-view-graph",
        "machines-view-list",
        "machines-link",
        "machines-sync",
        "machines-pair",
        "machines-add",
    ];
    ui.act(|window, _| {
        let row = window.find("machines-view-graph").bounds();
        for id in tools {
            let tool = window.find(id).bounds();
            assert!(
                (tool.center().y - row.center().y).abs() <= px(1.),
                "{id}, at {tool:?}, on another row"
            );
            assert!(in_dialog(window, id.into(), true), "{id} leaves the dialog");
        }
        for (id, name) in [
            ("machines-add", "Add machine"),
            ("machines-link", "Link…"),
            ("machines-pair", "Pair device…"),
            ("machines-sync", "Sync settings"),
        ] {
            assert_eq!(window.find(id).label(), Some(name));
        }
    });
    ui.act(|window, cx| window.click(chip("local", "box"), cx));
    ui.wait_until("the link in the inspector", |window, _, _| {
        window.try_find("link-state").is_some()
    });
    ui.settle();
    ui.act(|window, _| {
        let span = [node("local"), node("box"), chip("local", "box")];
        assert_revealed(window, &span, "link-state");
    });
    ui.shot("link-selected");
    let down = ScrollDelta::Pixels(point(px(0.), px(-5000.)));
    ui.act(|window, cx| window.scroll("machine-graph-view", down, cx));
    ui.wait_until("Unlink in sight", |window, _, _| {
        is_usable(window, "mesh-unlink") && in_dialog(window, "mesh-unlink".into(), true)
    });
    ui.settle();
    ui.shot("link-selected-scrolled");

    ui.click("machines-view-list");
    ui.wait_until("the list", |window, _, _| {
        is_visible(window, "machine-row-local")
    });
    ui.click("machine-row-local");
    // Below the list, maybe past the dialog's foot.
    ui.wait_until("this machine in the inspector", |window, _, _| {
        window.try_find("machine-clone-folder-local").is_some()
    });
    ui.settle();
    ui.shot("machines-view-list");
    ui.act(|window, _| {
        for id in ["machine-row-box", "machine-clone-folder-local"] {
            assert!(
                in_dialog(window, id.into(), false),
                "{id} leaves the dialog"
            );
        }
    });
}

/// The page lists this machine first, then the others as the settings
/// do, each saying how it is doing in the page's words. The inspector
/// opens on the row picked; Sync settings and Add machine take it over
/// from the toolbar, and removing the machine shown closes it.
#[test]
fn the_list_picks_the_machine_the_inspector_shows() {
    let local = FakeDaemon::start(Script::default());
    let remote = FakeDaemon::start(Script::default());
    let DaemonTarget::Socket(remote_socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    let mut settings = Settings::default();
    // "gone" has no daemon to reach.
    settings.machines = vec![RemoteMachine::new("box"), RemoteMachine::new("gone")];
    let mut ui = Harness::open_with(
        "machine-list",
        local.target(),
        Some(local),
        Machines {
            settings,
            remote_sockets: vec![("box".to_owned(), remote_socket)],
            ..Machines::default()
        },
    );
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    let says = |window: &Window, id: &'static str| {
        window
            .try_find(id)
            .and_then(|state| state.label().map(str::to_owned))
    };
    ui.wait_until("each machine's state", |window, _, _| {
        says(window, "machine-state-local").as_deref() == Some("Online")
            && says(window, "machine-state-box").as_deref() == Some("Online")
            && says(window, "machine-state-gone").as_deref() == Some("Unreachable")
    });
    ui.act(|window, _| {
        let tops: Vec<_> = ["machine-row-local", "machine-row-box", "machine-row-gone"]
            .map(|id| window.find(id).bounds().top())
            .into();
        assert!(
            tops.is_sorted(),
            "this machine first, then the settings' order: {tops:?}"
        );
        assert_eq!(window.find("machine-row-local").checked(), Some(false));
        assert!(
            !is_visible(window, "machine-inspector"),
            "nothing until a row is picked"
        );
    });
    ui.shot("nothing");

    inspect_machine(&mut ui, "local");
    ui.act(|window, _| {
        assert_eq!(window.find("machine-row-local").checked(), Some(true));
        assert!(!is_visible(window, "machine-name-box"));
        assert!(
            !is_visible(window, "remove-machine-local"),
            "this machine stays"
        );
    });
    ui.shot("local");

    inspect_machine(&mut ui, "box");
    ui.act(|window, _| {
        assert_eq!(window.find("machine-row-box").checked(), Some(true));
        assert_eq!(window.find("machine-row-local").checked(), Some(false));
        assert!(!is_visible(window, "machine-name-local"));
        assert_eq!(
            window.find("machine-reached-box").label(),
            Some("ssh"),
            "box's own settings"
        );
        assert_eq!(
            says(window, "machine-head-state-box").as_deref(),
            Some("Online")
        );
    });
    ui.shot("box");

    open_sync(&mut ui);
    ui.act(|window, _| {
        assert_eq!(window.find("machines-sync").checked(), Some(true));
        assert_eq!(window.find("machine-row-box").checked(), Some(false));
        assert!(!is_visible(window, "machine-name-box"));
    });
    ui.shot("sync");
    open_add_machine(&mut ui);
    ui.click("machine-inspector-close");

    inspect_machine(&mut ui, "box");
    ui.click("remove-machine-box");
    ui.click("confirm-ok");
    ui.wait_until("box gone, and the inspector closed", |window, _, _| {
        !is_visible(window, "machine-row-box") && !is_visible(window, "machine-inspector")
    });
    ui.cx.update(|cx| {
        let ids: Vec<String> = cx
            .global::<Settings>()
            .machines
            .iter()
            .map(|machine| machine.id.to_string())
            .collect();
        assert_eq!(ids, ["gone"]);
    });
}

/// Each machine's fields on the Machines page carry a name, and an element
/// ID, of their own that says which machine they belong to, so a screen
/// reader tells "Clone folder" on this machine from the one on a remote
/// machine; two machines that share a label are told apart by their IDs.
/// About's buttons for each machine's daemon follow the same names.
#[test]
fn each_machines_fields_are_named_after_it() {
    let local = FakeDaemon::start(Script::default());
    let remote = FakeDaemon::start(Script::default());
    let DaemonTarget::Socket(remote_socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    let mut ui = Harness::open_with(
        "machine-names",
        local.target(),
        Some(local),
        Machines {
            remote_sockets: vec![("box".to_owned(), remote_socket)],
            ..Machines::default()
        },
    );
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    inspect_machine(&mut ui, "local");
    ui.act(|window, _| {
        assert_named(
            window,
            &[
                ("Name on local", "machine-name-local"),
                ("Clone folder on local", "machine-clone-folder-local"),
            ],
        );
    });
    open_add_machine(&mut ui);
    ui.click("new-machine-host");
    ui.act(|window, cx| window.input("box", cx));
    ui.click("add-machine");
    super::add_setup::leave_setup(&mut ui);
    ui.wait_until("the box's fields, in the inspector", |window, _, _| {
        is_visible(window, "remove-machine-box")
    });
    ui.shot("added");

    let named = [
        ("Name on box", "machine-name-box"),
        ("Icon on box", "machine-icon-box"),
        ("Rho path on box", "machine-rho-box"),
        ("Clone folder on box", "machine-clone-folder-box"),
        ("Remove box", "remove-machine-box"),
    ];
    ui.act(|window, _| assert_named(window, &named));

    // Typing into a field found by its name sets that machine's setting.
    click_label(&mut ui, "Clone folder on box");
    ui.act(|window, cx| window.input("~/src", cx));
    ui.cx.update(|cx| {
        let settings = cx.global::<Settings>();
        let box_folder = settings
            .machine("box")
            .map(|box_| box_.clone_folder.as_str());
        assert_eq!(box_folder, Some("~/src"));
        assert_eq!(
            settings.local_clone_folder, "/nonexistent/clones",
            "this machine's, as the harness sets it, is untouched"
        );
    });

    // This machine's name, emptied, goes back to "local", setting and field.
    inspect_machine(&mut ui, "local");
    click_label(&mut ui, "Name on local");
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.press("backspace", cx);
    });
    ui.frame();
    ui.act(|window, cx| {
        assert_eq!(cx.global::<Settings>().local_label, "local");
        let field = window.find_by_label("Name on local");
        assert_eq!(field.value(), Some("local"), "the field shows it again");
    });

    // A name's words are typed one after another, and the space at its end,
    // which a pasted line break leaves, isn't saved.
    ui.act(|window, cx| window.press("secondary-a", cx));
    for (typed, saved) in [("my ", "my"), ("mac ", "my mac")] {
        ui.act(|window, cx| window.input(typed, cx));
        ui.cx
            .update(|cx| assert_eq!(cx.global::<Settings>().local_label, saved));
    }
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.press("backspace", cx);
    });

    // The box takes this machine's label: each then adds its ID.
    share_the_local_label(&mut ui);

    open_settings_page(&mut ui, "About");
    ui.wait_until(
        "each daemon's Stop, named after its machine",
        |window, _, _| {
            is_visible(window, "about-stop-local") && is_visible(window, "about-stop-box")
        },
    );
    ui.shot("about");
    ui.act(|window, _| {
        assert_named(
            window,
            &[
                ("Stop on local (local)", "about-stop-local"),
                ("Stop on local (box)", "about-stop-box"),
            ],
        );
    });
}

/// In a page, the Name field shows what the server's Rho calls it. Typing
/// over that and back saves no name: the settings are the desktop's too.
#[test]
fn a_page_saves_no_name_the_server_gave() {
    let mut ui = Harness::start("machine-server-name", Script::default());
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    inspect_machine(&mut ui, "local");
    click_label(&mut ui, "Name on local");
    ui.cx.update(|cx| {
        let id = rho_ui_core::DaemonId::new("00000000-0000-4000-8000-000000000001").unwrap();
        let server = rho_ui_core::DaemonIdentity::new(id, "devbox");
        crate::machines::ServerName::set(Some(&server), cx);
    });
    ui.frame();
    ui.act(|window, _| {
        let field = window.find_by_label("Name on devbox");
        assert_eq!(field.value(), Some("devbox"));
    });
    for (typed, saved) in [("studio", "studio"), ("devbox", "local")] {
        ui.act(|window, cx| {
            window.press("secondary-a", cx);
            window.input(typed, cx);
        });
        ui.cx
            .update(|cx| assert_eq!(cx.global::<Settings>().local_label, saved));
    }
}

/// Names box as this machine is named, "local": each machine's controls
/// then add its ID to their names.
fn share_the_local_label(ui: &mut Harness) {
    inspect_machine(ui, "box");
    click_label(ui, "Name on box");
    ui.act(|window, cx| window.input("local", cx));
    ui.cx.update(|cx| {
        let label = cx
            .global::<Settings>()
            .machine("box")
            .map(|box_| box_.label.clone());
        assert_eq!(label.as_deref(), Some("local"));
    });
    ui.frame();
    ui.act(|window, _| {
        assert_named(
            window,
            &[
                ("Clone folder on local (box)", "machine-clone-folder-box"),
                ("Remove local (box)", "remove-machine-box"),
            ],
        );
    });
    inspect_machine(ui, "local");
    ui.act(|window, _| {
        assert_named(
            window,
            &[(
                "Clone folder on local (local)",
                "machine-clone-folder-local",
            )],
        );
    });
}

/// A machine's icon, chosen from the button its Name field starts with,
/// fits in the field at every UI scale, beside the text; it goes to the
/// settings and shows as chosen when the grid opens again;
/// this machine's stays unset, showing its default. A page that differs by
/// machine lists them, with their icons, in a dropdown of rho-ui's own,
/// which shows the one picked.
#[test]
fn a_machines_icon_is_chosen_from_its_name_field() {
    let local = FakeDaemon::start(Script::default());
    let remote = FakeDaemon::start(Script::default());
    let DaemonTarget::Socket(remote_socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("box")];
    let mut ui = Harness::open_with(
        "machine-icon",
        local.target(),
        Some(local),
        Machines {
            settings,
            remote_sockets: vec![("box".to_owned(), remote_socket)],
            ..Machines::default()
        },
    );
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    inspect_machine(&mut ui, "box");
    // 100 last: the rest of the test runs at the default.
    for percent in [80, 150, 100] {
        set_ui_scale(&mut ui, percent);
        ui.act(assert_icon_fits);
        ui.shot(&format!("field-{percent}"));
    }

    // Opens the grid and says which icons show as chosen: server, gpu.
    let open = |ui: &mut Harness| {
        ui.click("machine-icon-box");
        ui.wait_until("the icons", |window, _, _| {
            is_visible(window, "machine-icon-box=gpu")
        });
        ui.cx
            .update_window(ui.window, |_, window, _| {
                [
                    checked(window, "machine-icon-box=server"),
                    checked(window, "machine-icon-box=gpu"),
                ]
            })
            .expect("window is open")
    };
    assert_eq!(open(&mut ui), [Some(true), Some(false)], "the default");
    ui.shot("open");

    ui.click("machine-icon-box=gpu");
    ui.wait_until("the grid closed", |window, _, _| {
        !is_visible(window, "machine-icon-box=gpu")
    });
    ui.cx.update(|cx| {
        let settings = cx.global::<Settings>();
        let icon = settings.machine("box").and_then(|box_| box_.icon);
        assert_eq!(icon, Some(MachineIcon::Gpu));
        assert_eq!(settings.local_icon, None, "this machine's is untouched");
    });
    assert_eq!(open(&mut ui), [Some(false), Some(true)]);
    ui.shot("chosen");
    ui.act(|window, cx| window.press("escape", cx));

    open_settings_page(&mut ui, "Rho");
    ui.click("machine-picker-machine");
    click_menu_item(&mut ui, "box");
    ui.wait_until("the page on box", |window, _, _| {
        window
            .try_find("machine-picker-machine")
            .is_some_and(|picker| picker.label() == Some("Machine: box"))
    });
    ui.shot("rho-page");
}

/// Asserts that box's icon button sits inside its Name field, as wide as
/// its icon and caret, with the same clearance from the field's edge on
/// the left as above and below, and that the field's text starts after it.
fn assert_icon_fits(window: &mut Window, _: &mut App) {
    let field = window.find("machine-name-box=group").bounds();
    let button = window.find("machine-icon-box").bounds();
    let text = window.find_by_label("Name on box").bounds();
    let geometry = format!("field {field:?}, button {button:?}, text {text:?}");
    let insets = [
        button.left() - field.left(),
        button.top() - field.top(),
        field.bottom() - button.bottom(),
    ];
    assert!(
        insets.iter().all(|&inset| inset > px(0.)),
        "the button is inside the field: {geometry}"
    );
    assert!(
        insets
            .iter()
            .all(|&inset| (inset - insets[0]).abs() <= px(1.)),
        "even insets {insets:?}: {geometry}"
    );
    assert!(
        button.size.width > button.size.height,
        "a square button has no room for its caret beside the icon: {geometry}"
    );
    assert!(
        text.left() > button.right(),
        "the text starts after the button: {geometry}"
    );
}

/// Asserts that each name names one control, inside element `id`:
/// `find_by_label` fails on a name two controls share.
fn assert_named(window: &Window, named: &[(&str, &'static str)]) {
    for &(name, id) in named {
        let control = window.find_by_label(name);
        assert!(
            control.path().contains(&ElementId::from(id)),
            "{name:?} is in {id}: {:?}",
            control.path()
        );
    }
}
