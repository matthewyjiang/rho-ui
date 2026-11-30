//! Settings → Machines and About: the controls each machine has, as
//! assistive technology names them (`settings_view/machines.rs`,
//! `settings_view/about.rs`).

use crate::machine_icon::MachineIcon;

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
    for percent in [80, 150, 100] {
        set_ui_scale(&mut ui, percent);
        ui.act(assert_icon_fits);
        ui.shot(&format!("field-{percent}"));
    }
    for (appearance, name) in [(Appearance::Dark, "dark"), (Appearance::Light, "light")] {
        set_appearance(&mut ui, appearance);
        ui.act(|window, cx| window.hover("machine-icon-box", cx));
        settle(&mut ui);
        ui.shot(&format!("hovered-{name}"));
    }
    set_appearance(&mut ui, Appearance::Dark);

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
    let field = window.find("machine-name-box-group").bounds();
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

/// Sets Settings → UI scale to `percent`.
fn set_ui_scale(ui: &mut Harness, percent: u16) {
    ui.cx.update(|cx| {
        let mut settings = cx.global::<Settings>().clone();
        settings.ui_scale = UiScale::from_percent(percent).expect("a scale on offer");
        settings.apply(cx);
    });
    ui.frame();
}

/// Sets Settings → Appearance.
fn set_appearance(ui: &mut Harness, appearance: Appearance) {
    ui.cx.update(|cx| {
        let mut settings = cx.global::<Settings>().clone();
        settings.appearance = appearance;
        settings.apply(cx);
    });
    settle(ui);
}

/// Lets the field's color transitions finish.
fn settle(ui: &mut Harness) {
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.frame();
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
