//! The Machines page's ways in: Add machine, the Advanced menu, the page
//! without other machines, the last step of first-run setup, and what a
//! settings search finds (`settings_view/machines.rs`).

use super::machine_links::{chip, linking, node, open_machines};
use super::narrow_window::is_in_settings;
use super::*;

const WIDE: Size<Pixels> = size(px(1200.), px(800.));
/// The least a desktop window goes to.
const SMALLEST: (f32, f32) = (720., 480.);
const PHONE: (f32, f32) = (390., 844.);

/// The page in a wide window, with this machine linked with "box", and
/// both daemons, which the test keeps running.
fn two_linked(name: &'static str) -> (Harness, [FakeDaemon; 2]) {
    let remote = FakeDaemon::start(linking());
    let local = FakeDaemon::start(linking());
    local.link_with(&remote);
    let mut ui = open_machines(
        name,
        &local,
        &[("box", Some(&remote))],
        WIDE,
        StateDb::in_memory(),
    );
    ui.wait_until("the link", |window, _, _| {
        is_visible(window, chip("local", "box"))
    });
    (ui, [local, remote])
}

/// Picks `item` in the toolbar's Advanced menu.
pub(super) fn pick_advanced(ui: &mut Harness, item: &str) {
    ui.click("machines-advanced");
    click_menu_item(ui, item);
}

/// Picks the Advanced menu's item `index`, from 1, by keyboard alone.
fn press_advanced(ui: &mut Harness, index: usize) {
    ui.act(|window, cx| {
        for _ in 0..200 {
            if window.find("machines-advanced").focused() == Some(true) {
                return;
            }
            window.press("tab", cx);
        }
        panic!("Tab never reaches Advanced");
    });
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("the menu", |window, _, _| !menu_labels(window).is_empty());
    ui.act(|window, cx| {
        for _ in 0..index {
            window.press("down", cx);
        }
        window.press("enter", cx);
    });
}

/// The Advanced menu opens what each item names, over the graph, by
/// pointer or keyboard, and Copy settings lands in sight below it. The
/// address form doesn't stay behind Add machine, which keeps what was
/// typed there.
#[test]
fn advanced_opens_each_of_its_pages() {
    let (mut ui, _daemons) = two_linked("machines-page");
    ui.settle();
    shots(&mut ui, "page");
    ui.click("machines-advanced");
    ui.settle();
    shots(&mut ui, "menu");
    ui.act(|window, cx| window.press("escape", cx));

    press_advanced(&mut ui, 1);
    ui.wait_until("the Link dialog", |window, _, _| {
        is_visible(window, "link-from")
    });
    ui.act(|window, cx| window.press("escape", cx));
    super::configured::wait_gone(&mut ui, "link-from");

    pick_advanced(&mut ui, "Copy settings…");
    ui.wait_until("the machines to copy between", |window, _, _| {
        is_visible(window, "machine-picker-from")
    });
    ui.settle();
    shots(&mut ui, "copy");
    ui.click("machine-inspector-close");

    super::machines::open_add_machine(&mut ui);
    super::bridge::paste_into(&mut ui, "new-machine-host", "node0");
    ui.click("machine-inspector-close");
    press_advanced(&mut ui, 2);
    ui.wait_until("the address form", |window, _, _| {
        is_visible(window, "new-machine-address")
    });
    ui.act(|window, _| {
        assert!(!is_visible(window, "add-advanced"), "it leads only here");
    });
    shots(&mut ui, "address");
    ui.click("machine-inspector-close");
    super::machines::open_add_machine(&mut ui);
    ui.act(|window, _| {
        assert_eq!(window.find("new-machine-host").value(), Some("node0"));
    });
    ui.click("machine-inspector-close");
}

/// The toolbar's tools are inside the dialog.
fn assert_tools_fit(window: &Window) {
    for id in ["machines-pair", "machines-advanced", "machines-add"] {
        assert!(is_in_settings(window, id), "{id} leaves the dialog");
    }
}

/// The toolbar and the graph stay inside the dialog in the smallest window
/// and on a phone, where the graph shows both machines whole and the menu
/// opens Copy settings.
#[test]
fn small_windows_hold_the_tools_and_the_graph() {
    let (mut ui, _daemons) = two_linked("machines-small");
    for (step, room) in [("smallest", SMALLEST), ("phone", PHONE)] {
        scale_window(&mut ui, 100, room);
        shots(&mut ui, step);
        ui.act(|window, _| {
            assert_tools_fit(window);
            let foot = |id: &'static str| window.find(id).bounds().bottom();
            assert!(
                foot("machine-graph-view") <= foot("settings-view"),
                "the graph runs past the dialog: {step}"
            );
        });
    }
    ui.act(|window, _| {
        // Zoomed out to fit, the two cards reach from side to side.
        let graph = window.find("machine-graph").bounds();
        let left = window.find(node("local")).bounds().left() - graph.left();
        let right = graph.right() - window.find(node("box")).bounds().right();
        assert!(
            (left - right).abs() <= px(1.),
            "{left} free on the left and {right} on the right: a side is cut off"
        );
    });
    ui.click("machines-advanced");
    ui.settle();
    shots(&mut ui, "phone-menu");
    click_menu_item(&mut ui, "Copy settings…");
    ui.wait_until(
        "the machines to copy between, on a phone",
        |window, _, _| is_visible(window, "machine-picker-from"),
    );
}

/// Copy settings' controls and the tools fit a phone at the largest text.
/// It survives a window with no height left for the graph, as above a
/// phone's keyboard.
#[test]
fn copy_settings_fits_a_phone_at_the_largest_text() {
    let (mut ui, _daemons) = two_linked("machines-large-text");
    pick_advanced(&mut ui, "Copy settings…");
    ui.wait_until("the machines to copy between", |window, _, _| {
        is_visible(window, "machine-picker-from")
    });
    scale_window(&mut ui, 175, (667., 320.));
    scale_window(&mut ui, 175, PHONE);
    shots(&mut ui, "phone");
    ui.act(|window, _| {
        assert_tools_fit(window);
        let edge = window.find("machine-inspector").bounds().right();
        for id in [
            "machine-picker-from",
            "machine-picker-to",
            "sync-swap",
            "sync-reread",
        ] {
            let right = window.find(id).bounds().right();
            assert!(right <= edge, "{id} ends at {right}, past {edge}");
        }
    });
}

/// With no other machine, the page's own Add machine opens the form, in
/// the graph and in the list, and stays in sight on a phone.
#[test]
fn a_page_without_machines_offers_to_add_one() {
    let local = FakeDaemon::start(linking());
    let mut ui = open_machines("machines-none", &local, &[], WIDE, StateDb::in_memory());
    ui.wait_until("this machine's node", |window, _, _| {
        is_visible(window, node("local")) && is_visible(window, "machines-none-add")
    });
    ui.settle();
    shots(&mut ui, "graph");
    for view in ["machines-view-graph", "machines-view-list"] {
        ui.click(view);
        ui.click("machines-none-add");
        ui.wait_until("the form to add a machine", |window, _, _| {
            is_visible(window, "new-machine-host")
        });
        ui.click("machine-inspector-close");
    }
    ui.settle();
    shots(&mut ui, "list");
    scale_window(&mut ui, 100, PHONE);
    ui.act(|window, _| assert!(is_in_settings(window, "machines-none-add")));
    shots(&mut ui, "phone");
}

/// A settings search finds the page by its tools' names, and by the names
/// they had before.
#[test]
fn a_search_finds_the_tools_by_old_and_new_names() {
    let mut ui = Harness::start("machines-search", Script::default());
    open_settings(&mut ui);
    for query in [
        "sync settings",
        "copy settings",
        "link machines",
        "add by address",
        "pairing string",
        "pair device",
    ] {
        ui.act(|window, cx| window.press("secondary-f", cx));
        ui.act(|window, cx| {
            window.press("secondary-a", cx);
            window.input(query, cx);
        });
        ui.settle();
        ui.act(|window, _| {
            let found = window
                .find_all_by_label("Machines")
                .into_iter()
                .any(|row| row.visible() && row.path().contains(&"sidebar-item".into()));
            assert!(found, "{query:?} finds no Machines page");
        });
    }
}

/// The last step of setting up this machine leads on to Add machine. It
/// ends the setup first: closing Settings leaves the app, not the setup. A
/// draft waiting under the setup holds the keyboard, and doesn't stop it.
#[test]
fn setup_leads_on_to_adding_a_machine() {
    use super::onboarding::{next, onboarding, sign_in_with_key, unset, wait_for_models};
    let mut ui = Harness::start("machines-setup", unset());
    ui.wait_until("the welcome", |window, _, _| {
        is_usable(window, "onboarding-continue")
    });
    ui.act(|window, cx| window.press("secondary-n", cx));
    ui.wait_until("a draft under the setup", |_, cx, app| {
        app.draft().is_some() && onboarding(cx, app, &MachineId::local())
    });
    next(&mut ui);
    sign_in_with_key(&mut ui, "sk-fake");
    wait_for_models(&mut ui);
    next(&mut ui);
    ui.wait_until("the last step", |window, _, _| {
        is_usable(window, "onboarding-add-machine")
    });
    shots(&mut ui, "ready");
    ui.click("onboarding-add-machine");
    ui.wait_until("the form to add a machine", |window, cx, app| {
        !onboarding(cx, app, &MachineId::local()) && is_visible(window, "new-machine-host")
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.settle();
    shots(&mut ui, "add");
    ui.act(|window, cx| window.press("escape", cx));
    super::configured::wait_gone(&mut ui, "settings-view");
    ui.wait_until("the app", |window, cx, app| {
        !onboarding(cx, app, &MachineId::local()) && is_visible(window, "open-settings")
    });
}
