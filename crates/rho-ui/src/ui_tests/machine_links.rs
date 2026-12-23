//! Linking machines on Settings → Machines' graph: a drag from one machine
//! onto another opens the Link dialog, which links them both ways through
//! their daemons; the link's chip opens its grants, each changed on the
//! machine that keeps it; Unlink asks first; and Rename renames a machine
//! in its Rho (`settings_view/machines/link_dialog.rs`, `links.rs`,
//! `link_inspector.rs`, `rename.rs`).

use rho_ui_core::fake_daemon::{Answers, MeshMethods};
use rho_ui_core::{AwayReason, Folders, Grant, LinkState, ListenRefusal};

use super::*;
use crate::settings_view::{graph_element_id, graph_link_element_id, GraphItem};
use gpui_kit::{point, ScrollDelta};

/// Scrolls the graph's view down to the foot of the inspector below the
/// graph, once it shows.
pub(super) fn to_details(ui: &mut Harness) {
    ui.wait_until("the inspector", |window, _, _| {
        window.try_find("machine-inspector").is_some()
    });
    scroll_view(ui, -5000.);
}

/// Scrolls the graph's view back up to the graph.
pub(super) fn to_graph(ui: &mut Harness) {
    scroll_view(ui, 5000.);
}

fn scroll_view(ui: &mut Harness, by: f32) {
    let delta = ScrollDelta::Pixels(point(px(0.), px(by)));
    ui.act(|window, cx| window.scroll("machine-graph-view", delta, cx));
}

/// A folder a grant may name: absolute on the machine the tests run on,
/// as each fake daemon checks it.
pub(super) const FOLDER: &str = if cfg!(windows) {
    r"C:\srv\src"
} else {
    "/srv/src"
};

/// A fake daemon whose Rho links machines.
pub(super) fn linking() -> Script {
    Script {
        mesh: MeshMethods::Served,
        ..Script::default()
    }
}

/// The element ID of machine `id`'s node.
pub(super) fn node(id: &str) -> ElementId {
    graph_element_id(GraphItem::Machine(MachineId::from(id)))
}

/// The element ID of the link handle on machine `id`'s card.
pub(super) fn handle(id: &str) -> ElementId {
    rho_ui_widgets::graph::Selection::handle_element_id(GraphItem::Machine(MachineId::from(id)))
}

/// The element ID of the chip of the link between machines `a` and `b`.
pub(super) fn chip(a: &str, b: &str) -> ElementId {
    graph_link_element_id(
        GraphItem::Machine(MachineId::from(a)),
        GraphItem::Machine(MachineId::from(b)),
    )
}

/// Two hours ago, in Unix seconds, as a link's state says when.
pub(super) fn two_hours_ago() -> u64 {
    u64::try_from(crate::time::now_unix() - 2 * 3600).expect("after 1970")
}

/// Opens the select `select` and picks its `index`th option, counting
/// from 0, from the keyboard: Kit's options carry no label to find them by.
fn pick(ui: &mut Harness, select: &'static str, index: usize) {
    ui.click(select);
    ui.settle();
    ui.act(|window, cx| {
        for _ in 0..=index {
            window.press("down", cx);
        }
        window.press("enter", cx);
    });
}

/// Opens Settings → Machines with this machine, "workstation", on
/// `local`, which the test keeps running, and each of `remotes`, by host, on its fake daemon, or
/// unreachable without one, in a window of `window`, on `state`.
pub(super) fn open_machines(
    name: &'static str,
    local: &FakeDaemon,
    remotes: &[(&str, Option<&FakeDaemon>)],
    window: Size<Pixels>,
    state: StateDb,
) -> Harness {
    let mut settings = Settings::default();
    settings.local_label = "workstation".into();
    settings.machines = remotes
        .iter()
        .map(|(host, _)| RemoteMachine::new(host))
        .collect();
    let remote_sockets = remotes
        .iter()
        .filter_map(|(host, daemon)| {
            let DaemonTarget::Socket(socket) = (*daemon)?.target() else {
                panic!("a fake daemon listens on a socket");
            };
            Some(((*host).to_owned(), socket))
        })
        .collect();
    let mut ui = Harness::open_on(
        name,
        local.target(),
        None,
        Machines {
            settings,
            remote_sockets,
            window: Some(window),
            ..Machines::default()
        },
        state,
    );
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    ui
}

/// Presses Enter, which the dialog opens ready to link on, with `from`'s and `to`'s reads of their links held, as a
/// slow machine's. Every read asked before the two are linked goes out,
/// Link's own checks among them; the reads after, which show the new link,
/// go once the dialog has closed.
fn link_with_late_reads(ui: &mut Harness, from: &FakeDaemon, to: &FakeDaemon) {
    let both = [from, to];
    for daemon in both {
        daemon.hold(Answers::MeshLists);
    }
    ui.act(|window, cx| window.press("enter", cx));
    ui.poll(
        WAIT,
        "the machines linked",
        |ui| {
            ui.frame();
            // Each fake keeps the link before it answers Link, so this
            // stops before a read that shows the link goes out; one held
            // from before is dropped once Link is done, and asked again.
            if from.grant_to(to).is_some() && to.grant_to(from).is_some() {
                return true;
            }
            for daemon in both {
                if daemon.waiting(Answers::MeshLists) > 0 {
                    daemon.release(Answers::MeshLists);
                    daemon.hold(Answers::MeshLists);
                }
            }
            false
        },
        Harness::labels_seen,
    );
    super::configured::wait_gone(ui, "link-dialog");
    ui.wait_until("each machine's links read again", |_, _, _| {
        both.iter()
            .all(|daemon| daemon.waiting(Answers::MeshLists) > 0)
    });
    for daemon in both {
        daemon.release(Answers::MeshLists);
    }
}

/// A drag from this machine's handle onto box opens the Link dialog, which shows
/// what the link allows and links nothing until Link is pressed; then
/// both daemons keep the other with a new link's grant, and the view
/// scrolls to the inspector on the link once the page reads it. Its grants
/// change on the machine that keeps them, and Unlink asks, then unlinks
/// both.
#[test]
fn dragging_from_a_machines_handle_onto_another_links_them() {
    let remote = FakeDaemon::start(linking());
    let local = FakeDaemon::start(linking());
    let mut ui = open_machines(
        "machine-link",
        &local,
        &[("box", Some(&remote))],
        size(px(1366.), px(1000.)),
        StateDb::in_memory(),
    );
    ui.wait_until("both machines' nodes", |window, _, _| {
        is_visible(window, node("local")) && is_visible(window, node("box"))
    });
    ui.act(|window, _| {
        assert_eq!(
            window.find("machines-view-graph").checked(),
            Some(true),
            "the graph, once Rho links machines"
        );
        assert!(
            !is_visible(window, "machine-inspector"),
            "no inspector while nothing is selected"
        );
    });

    ui.act(|window, cx| window.drag_to(handle("local"), node("box"), cx));
    ui.wait_until("the link's preview", |window, _, _| {
        is_visible(window, "link-preview")
    });
    shot_dialog(&mut ui, "Link", "preview");
    assert_eq!(
        local.grant_to(&remote),
        None,
        "a drop links nothing by itself"
    );

    // The reads that show the new link come late, as from a slow machine:
    // the view still scrolls to its inspector once it shows.
    link_with_late_reads(&mut ui, &local, &remote);
    ui.wait_until(
        "the link's inspector in sight, with both grants",
        |window, _, _| {
            is_visible(window, "link-state")
                && ["grant-sessions-local", "grant-sessions-box"]
                    .iter()
                    .all(|grant| window.try_find(*grant).is_some())
        },
    );
    to_details(&mut ui);
    ui.wait_until("the link's chip, and its grants", |window, _, _| {
        window.try_find(chip("local", "box")).is_some() && is_visible(window, "grant-sessions-box")
    });
    assert_eq!(local.grant_to(&remote), Some(Grant::default()));
    assert_eq!(remote.grant_to(&local), Some(Grant::default()));
    ui.act(|window, _| {
        assert_eq!(window.find(chip("local", "box")).selected(), Some(true));
        assert_eq!(window.find("grant-sessions-box").checked(), Some(true));
    });
    ui.settle();
    ui.shot("linked");

    // "On box": what this machine's agents may do there, kept by box. A
    // second change made before box answers the first keeps the first.
    remote.hold(Answers::GrantChanges);
    ui.click("grant-sessions-box");
    ui.wait_until("the switch off at once", |window, _, _| {
        window.find("grant-sessions-box").checked() == Some(false)
    });
    ui.click("grant-folder-box");
    ui.wait_until("the folder field", |window, _, _| {
        is_visible(window, "grant-folder-path-box")
    });
    ui.click("grant-folder-path-box");
    ui.act(|window, cx| window.input(FOLDER, cx));
    ui.click("grant-folder-confirm-box");
    remote.release(Answers::GrantChanges);
    let kept = Grant {
        sessions: false,
        folders: Folders::Only(vec![FOLDER.into()]),
        ..Grant::default()
    };
    ui.wait_until("box to keep both changes", |_, _, _| {
        remote.grant_to(&local).as_ref() == Some(&kept)
    });
    ui.wait_until("both shown", |window, _, _| {
        window.find("grant-sessions-box").checked() == Some(false)
            && is_visible(window, "grant-folder-any-box")
    });
    assert_eq!(
        local.grant_to(&remote),
        Some(Grant::default()),
        "this machine's own grant is untouched"
    );

    ui.click("mesh-unlink");
    shot_dialog(&mut ui, "Unlink", "unlink");
    assert!(
        local.grant_to(&remote).is_some(),
        "nothing is unlinked before the user confirms"
    );
    click_label(&mut ui, "Unlink");
    ui.wait_until("the link gone, and the inspector closed", |window, _, _| {
        !is_visible(window, chip("local", "box")) && !is_visible(window, "machine-inspector")
    });
    assert_eq!(local.grant_to(&remote), None);
    assert_eq!(remote.grant_to(&local), None, "unlinked on both");
}

/// Changes made to one machine's grants for two links in a row, faster
/// than it answers, all land, though Settings closes before they do.
#[test]
fn quick_changes_to_two_links_on_one_machine_all_land() {
    let (box_daemon, lab) = (FakeDaemon::start(linking()), FakeDaemon::start(linking()));
    let local = FakeDaemon::start(linking());
    local.link_with(&box_daemon);
    local.link_with(&lab);
    let mut ui = open_machines(
        "machine-link-queue",
        &local,
        &[("box", Some(&box_daemon)), ("lab", Some(&lab))],
        size(px(1366.), px(1000.)),
        StateDb::in_memory(),
    );
    ui.wait_until("both links", |window, _, _| {
        is_visible(window, chip("local", "box")) && is_visible(window, chip("local", "lab"))
    });
    local.hold(Answers::GrantChanges);
    ui.act(|window, cx| window.click(chip("local", "box"), cx));
    to_details(&mut ui);
    ui.wait_until("box's link", |window, _, _| {
        is_visible(window, "grant-sessions-local")
    });
    ui.click("grant-sessions-local");
    ui.click("grant-folder-local");
    ui.wait_until("the folder field", |window, _, _| {
        is_visible(window, "grant-folder-path-local")
    });
    ui.click("grant-folder-path-local");
    ui.act(|window, cx| window.input(FOLDER, cx));
    ui.click("grant-folder-confirm-local");
    to_graph(&mut ui);
    ui.act(|window, cx| window.click(chip("local", "lab"), cx));
    ui.wait_until("lab's link, its switch on", |window, _, _| {
        window.find("grant-sessions-local").checked() == Some(true)
    });
    to_details(&mut ui);
    ui.click("grant-sessions-local");
    close_dialogs(&mut ui);
    local.release(Answers::GrantChanges);
    let for_box = Grant {
        sessions: false,
        folders: Folders::Only(vec![FOLDER.into()]),
        ..Grant::default()
    };
    let for_lab = Grant {
        sessions: false,
        ..Grant::default()
    };
    ui.wait_until("every change kept", |_, _, _| {
        local.grant_to(&box_daemon).as_ref() == Some(&for_box)
            && local.grant_to(&lab).as_ref() == Some(&for_lab)
    });
}

/// A link says how many sessions one machine's sessions started on the
/// other; Show closes Settings and opens the newest, under its starter.
#[test]
fn a_link_shows_the_sessions_one_machine_started_on_the_other() {
    let remote = FakeDaemon::start(linking());
    let local = FakeDaemon::start(linking());
    keep(&local, &["s1"]);
    local.link_with(&remote);
    let lead = local.daemon_id();
    remote.start_from((&lead, "s1"), "worker", "Build and test", Started::Working);
    let mut ui = open_machines(
        "machine-link-sessions",
        &local,
        &[("box", Some(&remote))],
        size(px(1366.), px(1000.)),
        StateDb::in_memory(),
    );
    ui.wait_until("the link", |window, _, _| {
        is_visible(window, chip("local", "box"))
    });
    ui.act(|window, cx| window.click(chip("local", "box"), cx));
    to_details(&mut ui);
    ui.wait_until("the sessions started", |window, _, _| {
        is_visible(window, "link-started-0")
    });
    assert_eq!(
        ui.label("link-started-0").as_deref(),
        Some("1 session on box started from workstation")
    );
    ui.act(|window, _| {
        assert!(
            !is_visible(window, "link-started-1"),
            "box started none on this machine"
        );
    });
    ui.settle();
    ui.shot("sessions");
    ui.click("link-started-show-0");
    let worker = SessionKey::new(MachineId::from("box"), SessionId::from("worker"));
    ui.wait_until("the worker on screen", move |_, cx, app| {
        let on_screen = app.active_session().map(|view| view.read(cx).live().id);
        on_screen.as_ref() == Some(&worker)
    });
    super::configured::wait_gone(&mut ui, "machine-inspector");
}

/// A read of the links begun before an unlink, answered after it, doesn't
/// keep the link shown: another read follows it at once.
#[test]
fn a_read_from_before_an_unlink_doesnt_keep_the_link() {
    let remote = FakeDaemon::start(linking());
    let local = FakeDaemon::start(linking());
    local.link_with(&remote);
    let mut ui = open_machines(
        "machine-link-stale",
        &local,
        &[("box", Some(&remote))],
        size(px(1366.), px(1000.)),
        StateDb::in_memory(),
    );
    ui.wait_until("the link", |window, _, _| {
        is_visible(window, chip("local", "box"))
    });
    ui.act(|window, cx| window.click(chip("local", "box"), cx));
    let both = [&local, &remote];
    for daemon in both {
        daemon.hold(Answers::MeshLists);
    }
    ui.cx.advance_clock(Duration::from_secs(5));
    ui.wait_until("a read of each, from while linked", |_, _, _| {
        both.iter()
            .all(|daemon| daemon.waiting(Answers::MeshLists) > 0)
    });
    to_details(&mut ui);
    ui.click("mesh-unlink");
    click_label(&mut ui, "Unlink");
    ui.wait_until("unlinked, and the inspector closed", |window, _, _| {
        local.grant_to(&remote).is_none() && !is_visible(window, "machine-inspector")
    });
    for daemon in both {
        daemon.release(Answers::MeshLists);
    }
    ui.wait_until("the link gone", |window, _, _| {
        !is_visible(window, chip("local", "box"))
    });
}

/// One machine added twice, as over ssh and over its bridge, is one
/// machine: its link shows once, counting a session started on it once
/// though both entries list it, and it can't be linked with itself.
#[test]
fn one_machine_added_twice_links_once() {
    let mac = FakeDaemon::start(linking());
    let local = FakeDaemon::start(linking());
    keep(&local, &["s1"]);
    local.link_with(&mac);
    let lead = local.daemon_id();
    mac.start_from((&lead, "s1"), "worker", "Build and test", Started::Working);
    let mut ui = open_machines(
        "machine-link-twice",
        &local,
        &[("mac", Some(&mac)), ("mac-bridge", Some(&mac))],
        size(px(1366.), px(1000.)),
        StateDb::in_memory(),
    );
    ui.wait_until("the link", |window, _, _| {
        is_visible(window, chip("local", "mac")) && is_visible(window, node("mac-bridge"))
    });
    ui.settle();
    ui.act(|window, _| {
        assert!(
            !is_visible(window, chip("local", "mac-bridge")),
            "one link, not one per entry"
        );
    });
    ui.act(|window, cx| window.click(chip("local", "mac"), cx));
    ui.wait_until("both entries' lists", |_, cx, app| {
        let rows = app.listed_sessions(cx);
        ["mac", "mac-bridge"].iter().all(|machine| {
            rows.iter()
                .any(|(id, _)| id.machine.as_str() == *machine && id.id.as_str() == "worker")
        })
    });
    to_details(&mut ui);
    ui.wait_until("the sessions started", |window, _, _| {
        is_visible(window, "link-started-0")
    });
    assert_eq!(
        ui.label("link-started-0").as_deref(),
        Some("1 session on mac started from workstation")
    );
    to_graph(&mut ui);
    ui.act(|window, cx| window.drag_to(handle("mac"), node("mac-bridge"), cx));
    ui.settle();
    ui.act(|window, _| {
        assert!(!is_visible(window, "link-dialog"), "no link with itself");
    });
}

/// Two machines already linked, picked in Link…, show their link rather
/// than link again, which would reset what each allows.
#[test]
fn picking_two_linked_machines_shows_their_link() {
    let remote = FakeDaemon::start(linking());
    let local = FakeDaemon::start(linking());
    local.link_with(&remote);
    let mut ui = open_machines(
        "machine-link-again",
        &local,
        &[("box", Some(&remote))],
        size(px(1366.), px(1000.)),
        StateDb::in_memory(),
    );
    ui.wait_until("the link", |window, _, _| {
        is_visible(window, chip("local", "box"))
    });
    ui.act(|window, cx| window.click(node("box"), cx));
    ui.wait_until("box selected", |window, _, _| {
        window.try_find("machine-head-state-box").is_some()
    });
    ui.click("machines-link");
    ui.wait_until("the Link dialog", |window, _, _| {
        is_visible(window, "link-from")
    });
    pick(&mut ui, "link-to", 0);
    ui.wait_until("it says they are linked", |window, _, _| {
        is_visible(window, "link-already") && !is_visible(window, "link-preview")
    });
    ui.click("link-confirm");
    super::configured::wait_gone(&mut ui, "link-dialog");
    to_details(&mut ui);
    ui.wait_until("the link shown", |window, _, _| {
        is_visible(window, "mesh-unlink")
    });
}

/// A machine that can't listen for others says so in the dialog, on that
/// machine, with what to enable there, and links nothing.
#[test]
fn a_machine_that_cant_listen_says_why_in_the_dialog() {
    let remote = FakeDaemon::start(linking());
    remote.refuse_listen(
        ListenRefusal::NoOverlayAddress {
            why: "tailscale: not running; netbird: not installed".to_owned(),
        },
        "no Tailscale or NetBird address on box: connect one, or run \
         `rho daemon bridge setup --http`",
    );
    let local = FakeDaemon::start(linking());
    let mut ui = open_machines(
        "machine-link-refused",
        &local,
        &[("box", Some(&remote))],
        size(px(1366.), px(1000.)),
        StateDb::in_memory(),
    );
    ui.wait_until("box's node", |window, _, _| is_visible(window, node("box")));
    ui.click("machines-link");
    ui.wait_until("the Link dialog", |window, _, _| {
        is_visible(window, "link-from")
    });
    // Machines in the page's order: this one, then box.
    pick(&mut ui, "link-from", 0);
    pick(&mut ui, "link-to", 1);
    ui.click("link-confirm");
    ui.wait_until("why it failed", |window, _, _| {
        is_visible(window, "link-problem")
    });
    ui.act(|window, _| {
        assert_eq!(
            window.find("link-problem").label(),
            Some(
                "box needs Tailscale or NetBird. no Tailscale or NetBird address on box: connect one, or run `rho daemon bridge setup --http`\nRho is now listening on workstation.\n\
                 workstation: turned on systemd linger for this user"
            )
        );
        assert_eq!(
            window.find("link-confirm").label(),
            Some("Retry"),
            "the dialog stays to try again"
        );
    });
    ui.settle();
    ui.shot("cannot-listen");
    assert_eq!(local.grant_to(&remote), None, "nothing is linked");
}

/// A drop on a machine that can't take a link opens nothing: one whose
/// Rho is too old, and one Rho UI doesn't reach, which show no handle to
/// drag from; nor does a drop on empty canvas. A drop on a machine
/// already linked shows that link.
#[test]
fn a_drop_that_cant_link_opens_nothing() {
    let linked = FakeDaemon::start(linking());
    let old = FakeDaemon::start(Script::default());
    let local_daemon = FakeDaemon::start(linking());
    local_daemon.link_with(&linked);
    let mut ui = open_machines(
        "machine-link-drops",
        &local_daemon,
        &[("box", Some(&linked)), ("old", Some(&old)), ("gone", None)],
        size(px(1366.), px(1000.)),
        StateDb::in_memory(),
    );
    ui.wait_until("the nodes, and the link", |window, _, _| {
        is_visible(window, node("old"))
            && is_visible(window, node("gone"))
            && is_visible(window, chip("local", "box"))
    });
    ui.act(|window, _| {
        assert_eq!(
            window
                .find(SharedString::from("machine-node-state-old"))
                .label(),
            Some("Update Rho to link")
        );
    });
    for refused in ["old", "gone"] {
        ui.act(|window, _| {
            assert!(
                window.try_find(handle(refused)).is_none(),
                "{refused}'s handle"
            );
        });
        ui.act(|window, cx| window.drag_to(handle("local"), node(refused), cx));
        ui.settle();
        ui.act(|window, _| {
            assert!(
                !is_visible(window, "link-dialog"),
                "a drop on {refused} opens nothing"
            );
        });
    }
    ui.act(|window, cx| {
        let from = window.find(handle("local")).bounds().center();
        let empty =
            window.find("machine-graph").bounds().origin + gpui_kit::point(px(12.), px(12.));
        window.drag(from, empty, cx);
    });
    ui.settle();
    ui.act(|window, _| assert!(!is_visible(window, "link-dialog"), "a drop on the canvas"));
    ui.act(|window, cx| window.drag_to(handle("local"), node("box"), cx));
    ui.wait_until("the link in the inspector", |window, _, _| {
        is_visible(window, "link-state")
    });
    ui.act(|window, _| {
        assert!(!is_visible(window, "link-dialog"));
        assert_eq!(window.find(chip("local", "box")).selected(), Some(true));
    });
}

/// Add… on a machine Rho UI doesn't have, seen through a link, opens the
/// form that pairs with it, or in the page says why it can't.
#[test]
fn a_linked_machine_not_in_rho_ui_opens_the_form_that_adds_it() {
    let nas = FakeDaemon::start(linking());
    let local_daemon = FakeDaemon::start(linking());
    local_daemon.link_with(&nas);
    let mut ui = open_machines(
        "machine-peer",
        &local_daemon,
        &[],
        size(px(1366.), px(1000.)),
        StateDb::in_memory(),
    );
    let peer = graph_element_id(GraphItem::Peer(nas.daemon_id()));
    let shown = peer.clone();
    ui.wait_until("nas's card", move |window, _, _| {
        is_visible(window, shown.clone())
    });
    ui.settle();
    ui.act(|window, cx| window.click(peer, cx));
    ui.wait_until("nas in the inspector", |window, _, _| {
        is_usable(window, "peer-add")
    });
    ui.shot("inspector");
    ui.cx.update(|cx| cx.set_global(crate::keys::AsPage));
    ui.click("peer-add");
    ui.act(|window, cx| {
        assert_eq!(window.notifications(cx).len(), 1, "it says why");
        assert!(!is_visible(window, "new-machine-paste"));
    });
    ui.cx.update(|cx| {
        cx.remove_global::<crate::keys::AsPage>();
    });
    ui.click("peer-add");
    ui.wait_until("the pairing form", |window, _, _| {
        is_usable(window, "new-machine-paste")
    });
}

/// Opens the Machines page, whose shots are named `name`, on this machine
/// and the mac, which Rho UI doesn't reach and whose link from this
/// machine says it went away for `reason`, two hours ago. Rho UI knows the
/// mac by the daemon it last answered as. The daemons go with the harness:
/// each stops when it drops.
fn open_with_the_mac_away(name: &'static str, reason: AwayReason) -> (Harness, [FakeDaemon; 2]) {
    let mac = FakeDaemon::start(linking());
    let local_daemon = FakeDaemon::start(linking());
    local_daemon.link_with(&mac);
    let away = LinkState::Asleep {
        since: two_hours_ago(),
        reason,
    };
    local_daemon.set_link(&mac, &away, None);
    let state = StateDb::in_memory();
    state.set(Key::MachineDaemons, &format!("mac\t{}", mac.daemon_id()));
    let mut ui = open_machines(
        name,
        &local_daemon,
        &[("mac", None)],
        size(px(1366.), px(1000.)),
        state,
    );
    ui.wait_until("the link to mac", |window, _, _| {
        is_visible(window, chip("local", "mac"))
    });
    (ui, [local_daemon, mac])
}

/// What machine `id`'s node says of it.
fn node_says(ui: &mut Harness, id: &str) -> Option<String> {
    let mut says = None;
    ui.act(|window, _| {
        says = window
            .try_find(SharedString::from(format!("machine-node-state-{id}")))
            .and_then(|state| state.label().map(str::to_owned));
    });
    says
}

/// Opens the link between this machine and the mac in the inspector.
fn inspect_the_link_to_mac(ui: &mut Harness) {
    ui.act(|window, cx| window.click(chip("local", "mac"), cx));
    to_details(ui);
    ui.wait_until("the link's grants", |window, _, _| {
        is_visible(window, "grant-kept-mac")
    });
}

/// A link to a machine Rho UI doesn't reach shows it asleep, as the
/// machine Rho UI does reach says. Its grant there is read-only, as last
/// reported.
#[test]
fn a_grant_kept_on_a_sleeping_machine_is_read_only() {
    let (mut ui, _daemons) = open_with_the_mac_away("machine-link-asleep", AwayReason::Sleep);
    let says = node_says(&mut ui, "mac");
    assert!(
        says.as_deref()
            .is_some_and(|says| says.starts_with("Asleep since")),
        "mac is asleep, not unreachable: {says:?}"
    );
    ui.act(|window, _| {
        assert_eq!(
            window.find(chip("local", "mac")).label(),
            Some("workstation and mac: Waits for mac"),
            "named as Rho UI names it"
        );
    });
    inspect_the_link_to_mac(&mut ui);
    ui.act(|window, _| {
        assert!(window
            .find("link-state")
            .label()
            .is_some_and(|says| says.contains("Asleep since")));
        assert_eq!(
            window.find("grant-kept-mac").label(),
            Some("Kept on mac. Change it when mac is awake.")
        );
        assert!(
            !is_visible(window, "grant-sessions-mac"),
            "nothing to change"
        );
        assert!(
            is_visible(window, "grant-sessions-local"),
            "this machine's own grant can change"
        );
    });
    ui.settle();
    ui.shot("asleep");
}

/// A machine whose Rho stopped won't wake by itself: its node, its link's
/// chip and the link's details all call it unreachable, as the sidebar
/// does, never asleep.
#[test]
fn a_machine_whose_rho_stopped_is_unreachable_not_asleep() {
    let (mut ui, _daemons) = open_with_the_mac_away("machine-link-stopped", AwayReason::Stopping);
    let says = node_says(&mut ui, "mac");
    assert!(
        says.as_deref()
            .is_some_and(|says| says.starts_with("Unreachable since")),
        "mac is unreachable: {says:?}"
    );
    ui.act(|window, _| {
        assert_eq!(
            window.find(chip("local", "mac")).label(),
            Some("workstation and mac: Unreachable")
        );
    });
    inspect_the_link_to_mac(&mut ui);
    ui.act(|window, _| {
        let head = window.find("link-state").label().map(str::to_owned);
        assert!(
            head.as_deref()
                .is_some_and(|says| says.contains("Unreachable since") && !says.contains("Asleep")),
            "the link's head: {head:?}"
        );
        assert_eq!(
            head.as_deref()
                .map(|says| says.matches("Unreachable").count()),
            Some(1),
            "the head says unreachable once: {head:?}"
        );
        assert_eq!(
            window.find("grant-kept-mac").label(),
            Some("Kept on mac. Change it once Rho UI reaches mac.")
        );
    });
    ui.settle();
    ui.shot("stopped");
}

/// Rename… in a machine's menu renames it in its Rho, and in Rho UI, where
/// its Name field shows the new name.
#[test]
fn renaming_a_machine_renames_it_in_its_rho() {
    let local = FakeDaemon::start(linking());
    let remote = FakeDaemon::start(linking());
    let mut ui = open_machines(
        "machine-rename",
        &local,
        &[("box", Some(&remote))],
        size(px(1366.), px(1000.)),
        StateDb::in_memory(),
    );
    ui.wait_until("box's node", |window, _, _| is_visible(window, node("box")));
    ui.act(|window, cx| window.click(node("box"), cx));
    ui.wait_until("its menu", |window, _, _| {
        is_visible(window, "machine-menu-box")
    });
    ui.click("machine-menu-box");
    click_menu_item(&mut ui, "Rename…");
    ui.wait_until("the name field", |window, _, _| {
        is_visible(window, "rename-name")
    });
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.input("lab", cx);
    });
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("the dialog closed", |window, _, _| {
        !is_visible(window, "rename-name")
    });
    assert_eq!(remote.machine_name(), "lab");
    ui.frame();
    ui.act(|window, cx| {
        let label = cx
            .global::<Settings>()
            .machine("box")
            .map(|machine| machine.label.clone());
        assert_eq!(label.as_deref(), Some("lab"));
        assert_eq!(window.find("machine-name-box").value(), Some("lab"));
    });
}
