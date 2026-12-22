//! Changing what a linked machine may do, in the link inspector: each
//! control changes its part of the grant alone, through
//! `rho/mesh/grant/update`, naming the machine by its daemon's id; a mode a
//! newer Rho names locks its picker alone; and a Rho 3.16 machine, which
//! changes a grant only with `grant/set`, gets the whole grant
//! (`settings_view/machines/link_inspector.rs`, `machines/links.rs`).

use rho_ui_core::fake_daemon::{Answers, GrantCall, MeshMethods};
use rho_ui_core::{Folders, Grant, GrantChange, PermissionMode};

use super::machine_links::{chip, linking, open_machines, to_details, FOLDER};
use super::*;

/// A second folder a grant may name, as [`FOLDER`].
const OTHER_FOLDER: &str = if cfg!(windows) {
    r"C:\srv\docs"
} else {
    "/srv/docs"
};

/// Opens Settings → Machines on this machine, "workstation", linked with
/// box, whose daemon serves `mesh`, and shows their link in the inspector;
/// shots are named `name`. Answers the two daemons, this machine's first.
fn open_the_link(name: &'static str, mesh: MeshMethods) -> (Harness, [FakeDaemon; 2]) {
    open_the_link_allowing(name, mesh, &Grant::default())
}

/// [`open_the_link`], with box letting this machine do `grant`.
fn open_the_link_allowing(
    name: &'static str,
    mesh: MeshMethods,
    grant: &Grant,
) -> (Harness, [FakeDaemon; 2]) {
    let local = FakeDaemon::start(linking());
    let remote = FakeDaemon::start(Script {
        mesh,
        ..Script::default()
    });
    local.link_with(&remote);
    remote.allow(&local, grant);
    let mut ui = open_machines(
        name,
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
    ui.wait_until("box's grant", |window, _, _| {
        is_visible(window, "grant-sessions-box") || is_visible(window, "grant-kept-box")
    });
    (ui, [local, remote])
}

/// Opens box's mode picker and moves `ups` rows up from the mode it
/// shows, then picks that row.
fn pick_mode_above(ui: &mut Harness, ups: usize) {
    ui.click("grant-mode-box");
    ui.settle();
    ui.act(|window, cx| {
        for _ in 0..ups {
            window.press("up", cx);
        }
        window.press("enter", cx);
    });
}

/// Types `folder` into Add folder's field on box, opening it unless open
/// from the last, and adds it with Enter, which leaves the field open for
/// another.
fn add_folder(ui: &mut Harness, folder: &str) {
    type_folder(ui, folder);
    ui.act(|window, cx| window.press("enter", cx));
    ui.settle();
    ui.act(|window, _| assert!(is_visible(window, "grant-folder-path-box")));
}

/// Types `folder` into Add folder's field on box, as [`add_folder`] does,
/// and leaves it there.
fn type_folder(ui: &mut Harness, folder: &str) {
    ui.settle();
    let mut open = false;
    ui.act(|window, _| open = is_visible(window, "grant-folder-path-box"));
    if !open {
        ui.click("grant-folder-box");
    }
    ui.wait_until("the folder field", |window, _, _| {
        is_visible(window, "grant-folder-path-box")
    });
    ui.click("grant-folder-path-box");
    ui.act(|window, cx| window.input(folder, cx));
}

/// The update `change` makes to what this machine, `local`, may do.
fn update(local: &FakeDaemon, change: GrantChange) -> GrantCall {
    GrantCall::Update {
        machine: local.daemon_id().to_string(),
        change,
    }
}

/// Each control of box's grant sends box the part it changes alone,
/// naming this machine by its daemon's id: the switch, the mode, a folder
/// added, a folder removed and Any folder. A folder typed and not added is
/// gone once the inspector shows something else, so it can't be added to
/// another link's grant.
#[test]
fn each_control_changes_only_its_part() {
    let (mut ui, [local, remote]) = open_the_link("machine-grant-parts", MeshMethods::Served);
    let sent = &remote;
    let calls =
        |count: usize| move |_: &Window, _: &App, _: &RhoApp| sent.grant_calls().len() == count;
    ui.settle();
    ui.shot("before");
    type_folder(&mut ui, OTHER_FOLDER);
    ui.click("machine-inspector-close");
    configured::wait_gone(&mut ui, "grant-sessions-box");
    ui.act(|window, cx| window.click(chip("local", "box"), cx));
    to_details(&mut ui);
    ui.wait_until("the link again", |window, _, _| {
        is_visible(window, "grant-sessions-box")
    });

    pick_mode_above(&mut ui, 3);
    ui.wait_until("the mode sent", calls(1));
    ui.settle();
    ui.shot("mode");
    add_folder(&mut ui, FOLDER);
    ui.wait_until("the folder sent", calls(2));
    add_folder(&mut ui, OTHER_FOLDER);
    ui.wait_until("the second folder sent", calls(3));
    ui.wait_until("both folders shown", |window, _, _| {
        is_visible(window, "grant-folder-remove-box=1")
    });
    ui.settle();
    ui.shot("folder");
    ui.click("grant-sessions-box");
    ui.wait_until("the switch sent", calls(4));
    ui.click("grant-folder-remove-box=0");
    ui.wait_until("the removal sent", calls(5));
    ui.click("grant-folder-any-box");
    ui.wait_until("any folder sent", calls(6));

    let folders = |folders: &[&str]| GrantChange {
        folders: Some(Folders::Only(folders.iter().map(Into::into).collect())),
        ..GrantChange::default()
    };
    assert_eq!(
        remote.grant_calls(),
        [
            GrantChange {
                up_to: Some(PermissionMode::Supervised),
                ..GrantChange::default()
            },
            folders(&[FOLDER]),
            folders(&[FOLDER, OTHER_FOLDER]),
            GrantChange {
                sessions: Some(false),
                ..GrantChange::default()
            },
            folders(&[OTHER_FOLDER]),
            GrantChange {
                folders: Some(Folders::Any),
                ..GrantChange::default()
            },
        ]
        .map(|change| update(&local, change))
    );
    assert_eq!(
        remote.grant_to(&local),
        Some(Grant {
            sessions: false,
            up_to: Some(PermissionMode::Supervised),
            folders: Folders::Any,
        })
    );
}

/// Changes to different parts asked before box answers the first all
/// land, the later of two to one part winning, and none undoes a part
/// another client of box changed meanwhile.
#[test]
fn quick_changes_to_two_parts_both_land() {
    let (mut ui, [local, remote]) = open_the_link("machine-grant-quick", MeshMethods::Served);
    remote.hold(Answers::GrantChanges);
    ui.click("grant-sessions-box");
    ui.wait_until("the switch off at once", |window, _, _| {
        window.find("grant-sessions-box").checked() == Some(false)
    });
    pick_mode_above(&mut ui, 1);
    ui.wait_until("Auto at once", |window, _, _| {
        window.find("grant-mode-box").value() == Some("Auto")
    });
    pick_mode_above(&mut ui, 1);
    // As `rho machines allow` on box would, while Rho UI shows any folder.
    remote.allow(
        &local,
        &Grant {
            folders: Folders::Only(vec![FOLDER.into()]),
            ..Grant::default()
        },
    );
    remote.release(Answers::GrantChanges);
    let kept = Grant {
        sessions: false,
        up_to: Some(PermissionMode::AllowEdits),
        folders: Folders::Only(vec![FOLDER.into()]),
    };
    ui.wait_until("box to keep both, and the folder", |_, _, _| {
        remote.grant_to(&local).as_ref() == Some(&kept)
    });
    assert_eq!(remote.grant_calls().len(), 2, "the two modes went as one");
    ui.wait_until("the folder shown, as box kept it", |window, _, _| {
        is_visible(window, "grant-folder-any-box")
    });
}

/// A refused change says why until a change to its part lands, though a
/// change to another part, asked meanwhile, lands after it.
#[test]
fn a_refused_change_says_why_until_its_part_lands() {
    let (mut ui, [local, remote]) = open_the_link("machine-grant-refused", MeshMethods::Served);
    remote.hold(Answers::GrantChanges);
    add_folder(&mut ui, "relative/folder");
    ui.click("grant-sessions-box");
    remote.release(Answers::GrantChanges);
    ui.wait_until("the switch kept", |_, _, _| {
        remote.grant_to(&local).is_some_and(|grant| !grant.sessions)
    });
    ui.wait_until("the folder gone", |window, _, _| {
        !is_visible(window, "grant-folder-any-box")
    });
    ui.act(|window, _| {
        assert!(
            window
                .find("link-failure")
                .label()
                .is_some_and(|why| why.contains("not an absolute path")),
            "box's refusal stands"
        );
    });
    add_folder(&mut ui, FOLDER);
    ui.wait_until("the failure gone once folders land", |window, _, _| {
        !is_visible(window, "link-failure")
    });
}

/// A grant whose mode a newer Rho names keeps that mode: its picker is
/// read-only, and the rest of the grant changes as ever.
#[test]
fn a_newer_mode_locks_its_picker_alone() {
    let newer = Grant {
        up_to: None,
        ..Grant::default()
    };
    let (mut ui, [local, remote]) =
        open_the_link_allowing("machine-grant-newer", MeshMethods::Served, &newer);
    ui.act(|window, _| {
        assert_eq!(window.find("grant-mode-box").disabled(), Some(true));
        assert!(
            !is_visible(window, "grant-kept-box"),
            "the column stays editable"
        );
    });
    ui.settle();
    ui.shot("newer");
    ui.click("grant-sessions-box");
    let kept = Grant {
        sessions: false,
        ..newer
    };
    ui.wait_until("box to keep the switch, and its mode", |_, _, _| {
        remote.grant_to(&local).as_ref() == Some(&kept)
    });
}

/// A change box makes just after box lists this machine by another name,
/// before Rho UI reads its links again, lands: it names the machine by
/// its daemon's id.
#[test]
fn a_change_just_after_a_rename_lands() {
    let (mut ui, [local, remote]) = open_the_link("machine-grant-renamed", MeshMethods::Served);
    remote.hold(Answers::MeshLists);
    remote.call_linked(&local, "workstation-2");
    ui.click("grant-sessions-box");
    ui.wait_until("box to keep it", |_, _, _| {
        remote.grant_to(&local).is_some_and(|grant| !grant.sessions)
    });
    remote.release(Answers::MeshLists);
    ui.act(|window, _| {
        assert!(!is_visible(window, "link-failure"), "nothing failed");
    });
}

/// Rho 3.16 changes a grant only whole, by the machine's name: Rho UI
/// sends the grant as shown with the change made.
#[test]
fn rho_3_16_takes_the_whole_grant() {
    let (mut ui, [local, remote]) = open_the_link("machine-grant-set", MeshMethods::SetOnly);
    ui.click("grant-sessions-box");
    ui.wait_until("box to keep it", |_, _, _| !remote.grant_calls().is_empty());
    assert_eq!(
        remote.grant_calls(),
        [GrantCall::Set {
            machine: local.machine_name(),
            grant: Grant {
                sessions: false,
                ..Grant::default()
            },
        }]
    );
}

/// On Rho 3.16, a grant with a mode a newer Rho names, which Rho UI can't
/// send back whole, is read-only.
#[test]
fn rho_3_16_keeps_a_newer_mode_read_only() {
    let newer = Grant {
        up_to: None,
        ..Grant::default()
    };
    let (mut ui, _daemons) =
        open_the_link_allowing("machine-grant-set-newer", MeshMethods::SetOnly, &newer);
    ui.act(|window, _| {
        assert_eq!(
            window.find("grant-kept-box").label(),
            Some("Set by a newer Rho. Update Rho on box to change it.")
        );
        assert!(!is_visible(window, "grant-sessions-box"));
    });
    ui.settle();
    ui.shot("newer");
}
