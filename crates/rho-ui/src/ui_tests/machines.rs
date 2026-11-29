//! Settings → Machines and About: the controls each machine has, as
//! assistive technology names them (`settings_view/machines.rs`,
//! `settings_view/about.rs`).

use super::*;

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
    ui.wait_until("the Machines page", |window, _, _| {
        is_visible(window, "new-machine-host")
    });
    ui.click("new-machine-host");
    ui.act(|window, cx| window.input("box", cx));
    ui.click("add-machine");
    ui.wait_until("the box's fields", |window, _, _| {
        is_visible(window, "remove-machine-box")
    });
    ui.shot("added");

    let named = [
        ("Name on local", "machine-name-local"),
        ("Clone folder on local", "machine-clone-folder-local"),
        ("Name on box", "machine-name-box"),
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

    // The box takes this machine's label: each then adds its ID.
    click_label(&mut ui, "Name on box");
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
                (
                    "Clone folder on local (local)",
                    "machine-clone-folder-local",
                ),
                ("Clone folder on local (box)", "machine-clone-folder-box"),
                ("Remove local (box)", "remove-machine-box"),
            ],
        );
    });

    open_settings_page(&mut ui, "About");
    ui.wait_until(
        "each daemon's Stop, named after its machine",
        |window, _, _| {
            is_visible(window, "about-stop-local") && is_visible(window, "about-stop-box")
        },
    );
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
